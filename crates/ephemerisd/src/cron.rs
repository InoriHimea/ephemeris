//! Lightweight 5-field Cron scheduler supporting `Asia/Shanghai` & arbitrary IANA timezones (`T3-07`).

use chrono::{DateTime, Datelike, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use std::str::FromStr;

/// Parsed standard 5-field Cron expression: `minute hour day_of_month month day_of_week`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronSpec {
    minutes: Vec<u32>,
    hours: Vec<u32>,
    doms: Vec<u32>,
    months: Vec<u32>,
    dows: Vec<u32>, // 0 = Sunday .. 6 = Saturday
}

impl CronSpec {
    pub fn parse(expr: &str) -> Result<Self, String> {
        let parts: Vec<&str> = expr.split_whitespace().collect();
        if parts.len() != 5 {
            return Err(format!(
                "expected 5-field cron expression, got {} fields in '{expr}'",
                parts.len()
            ));
        }
        Ok(Self {
            minutes: parse_field(parts[0], 0, 59)?,
            hours: parse_field(parts[1], 0, 23)?,
            doms: parse_field(parts[2], 1, 31)?,
            months: parse_field(parts[3], 1, 12)?,
            dows: parse_field(parts[4], 0, 6)?,
        })
    }

    /// Evaluates whether the UTC timestamp `utc` matches this Cron schedule in `timezone`
    /// (defaults to `Asia/Shanghai` if empty).
    pub fn matches_in_tz(&self, utc: DateTime<Utc>, timezone: &str) -> Result<bool, String> {
        let tz_name = if timezone.is_empty() {
            "Asia/Shanghai"
        } else {
            timezone
        };
        let tz = Tz::from_str(tz_name).map_err(|_| format!("invalid IANA timezone: {tz_name}"))?;
        let local = tz.from_utc_datetime(&utc.naive_utc());
        let dow = local.weekday().num_days_from_sunday();
        Ok(self.minutes.contains(&local.minute())
            && self.hours.contains(&local.hour())
            && self.doms.contains(&local.day())
            && self.months.contains(&local.month())
            && self.dows.contains(&dow))
    }

    /// Computes the next matching Unix epoch milliseconds strictly after `after_utc`
    /// (searches forward up to 366 days minute-by-minute).
    pub fn next_run_epoch_ms(
        &self,
        after_utc: DateTime<Utc>,
        timezone: &str,
    ) -> Result<Option<i64>, String> {
        let mut cursor = after_utc
            .with_second(0)
            .and_then(|d| d.with_nanosecond(0))
            .unwrap_or(after_utc)
            + chrono::Duration::minutes(1);

        // Up to 366 days of minutes = 527,040 steps; fast-skip non-matching hours/days
        let tz = Tz::from_str(if timezone.is_empty() {
            "Asia/Shanghai"
        } else {
            timezone
        })
        .map_err(|_| format!("invalid IANA timezone: {timezone}"))?;

        for _ in 0..(366 * 24 * 60) {
            let local = tz.from_utc_datetime(&cursor.naive_utc());
            if !self.months.contains(&local.month()) || !self.doms.contains(&local.day()) {
                cursor += chrono::Duration::hours(1);
                cursor = cursor.with_minute(0).unwrap_or(cursor);
                continue;
            }
            if !self.hours.contains(&local.hour()) {
                cursor += chrono::Duration::hours(1);
                cursor = cursor.with_minute(0).unwrap_or(cursor);
                continue;
            }
            let dow = local.weekday().num_days_from_sunday();
            if self.dows.contains(&dow) && self.minutes.contains(&local.minute()) {
                return Ok(Some(cursor.timestamp_millis()));
            }
            cursor += chrono::Duration::minutes(1);
        }
        Ok(None)
    }
}

fn parse_field(field: &str, min: u32, max: u32) -> Result<Vec<u32>, String> {
    let mut values = Vec::new();
    for segment in field.split(',') {
        let (range_part, step) = match segment.split_once('/') {
            Some((r, s)) => {
                let step_val: u32 = s
                    .parse()
                    .map_err(|_| format!("invalid cron step '{s}' in '{field}'"))?;
                if step_val == 0 {
                    return Err("cron step must be > 0".into());
                }
                (r, step_val)
            }
            None => (segment, 1),
        };

        let (start, end) = if range_part == "*" {
            (min, max)
        } else if let Some((a, b)) = range_part.split_once('-') {
            let s: u32 = a.parse().map_err(|_| format!("invalid cron start '{a}'"))?;
            let e: u32 = b.parse().map_err(|_| format!("invalid cron end '{b}'"))?;
            (s, e)
        } else {
            let v: u32 = range_part
                .parse()
                .map_err(|_| format!("invalid cron value '{range_part}'"))?;
            (v, v)
        };

        if start < min || end > max || start > end {
            return Err(format!(
                "cron value out of range [{min}..={max}] in '{segment}'"
            ));
        }
        let mut cur = start;
        while cur <= end {
            if !values.contains(&cur) {
                values.push(cur);
            }
            cur = cur.saturating_add(step);
        }
    }
    values.sort_unstable();
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cron_matches_asia_shanghai_04_and_16_daily() {
        let spec = CronSpec::parse("0 4,16 * * *").unwrap();
        // 2026-12-11 04:00:00 Asia/Shanghai == 2026-12-10 20:00:00 UTC
        let dt_utc = DateTime::parse_from_rfc3339("2026-12-10T20:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert!(spec.matches_in_tz(dt_utc, "Asia/Shanghai").unwrap());

        // Next run after 04:00 CST should be 16:00 CST (08:00 UTC next morning)
        let next_ms = spec
            .next_run_epoch_ms(dt_utc, "Asia/Shanghai")
            .unwrap()
            .unwrap();
        let next_utc = DateTime::from_timestamp_millis(next_ms).unwrap();
        assert_eq!(next_utc.to_rfc3339(), "2026-12-11T08:00:00+00:00");
    }
}
