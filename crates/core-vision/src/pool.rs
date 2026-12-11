//! Process-global shared thread-safe inference pool with bounded concurrency (`T2-07`).
//!
//! Ensures multi-instance concurrent sessions share ONE loaded feature index & ONNX runtime
//! pool in memory with zero RAM multiplication while bounding simultaneous inference permits.

use crate::features::{
    compute_center_dhash64, extract_center_embedding_128, FeatureIndex, MatchDecision, VisionError,
    CARD_NORM_HEIGHT, CARD_NORM_WIDTH,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use tokio::sync::Semaphore;

/// Configuration for the process-global inference pool.
#[derive(Debug, Clone)]
pub struct InferencePoolConfig {
    pub max_concurrent_jobs: usize,
    pub onnx_model_path: Option<String>,
}

impl Default for InferencePoolConfig {
    fn default() -> Self {
        Self {
            max_concurrent_jobs: 4,
            onnx_model_path: None,
        }
    }
}

/// Thread-safe shared inference pool owned once per `ephemerisd` process (`Arc<SharedInferencePool>`).
pub struct SharedInferencePool {
    config: InferencePoolConfig,
    index: RwLock<Arc<FeatureIndex>>,
    semaphore: Semaphore,
    total_inferences: AtomicU64,
}

impl SharedInferencePool {
    pub fn new(config: InferencePoolConfig, index: FeatureIndex) -> Arc<Self> {
        let permits = config.max_concurrent_jobs.max(1);
        Arc::new(Self {
            config,
            index: RwLock::new(Arc::new(index)),
            semaphore: Semaphore::new(permits),
            total_inferences: AtomicU64::new(0),
        })
    }

    /// Hot-swaps the loaded `.ephpack` feature index atomically without interrupting concurrent readers.
    pub fn reload_index(&self, new_index: FeatureIndex) {
        let mut guard = self.index.write().expect("poisoned feature index lock");
        *guard = Arc::new(new_index);
    }

    pub fn config(&self) -> &InferencePoolConfig {
        &self.config
    }

    pub fn available_permits(&self) -> usize {
        self.semaphore.available_permits()
    }

    pub fn total_inferences(&self) -> u64 {
        self.total_inferences.load(Ordering::Relaxed)
    }

    /// Returns memory footprint of the single shared feature index (constant across N sessions).
    pub fn shared_index_memory_bytes(&self) -> usize {
        self.index
            .read()
            .expect("poisoned feature index lock")
            .memory_bytes()
    }

    /// Classifies a normalized `128x140` RGBA card cell under bounded concurrency.
    pub async fn classify_card_128x140(&self, rgba: &[u8]) -> Result<MatchDecision, VisionError> {
        let _permit = self
            .semaphore
            .acquire()
            .await
            .map_err(|e| VisionError::InferenceError(format!("semaphore closed: {e}")))?;

        let phash = compute_center_dhash64(rgba, CARD_NORM_WIDTH, CARD_NORM_HEIGHT)?;
        let vec = extract_center_embedding_128(rgba, CARD_NORM_WIDTH, CARD_NORM_HEIGHT)?;
        let index_snapshot = Arc::clone(&self.index.read().expect("poisoned feature index lock"));
        let decision = index_snapshot.search(phash, &vec);
        self.total_inferences.fetch_add(1, Ordering::Relaxed);
        Ok(decision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::FeatureRecord;

    #[tokio::test]
    async fn shared_pool_serves_concurrent_sessions_with_single_memory_instance() {
        let card = vec![120u8; (CARD_NORM_WIDTH * CARD_NORM_HEIGHT * 4) as usize];
        let ph = compute_center_dhash64(&card, CARD_NORM_WIDTH, CARD_NORM_HEIGHT).unwrap();
        let emb = extract_center_embedding_128(&card, CARD_NORM_WIDTH, CARD_NORM_HEIGHT).unwrap();
        let idx = FeatureIndex::new(
            vec!["svt:100100".into()],
            vec![FeatureRecord {
                asset_id_idx: 0,
                phash: ph,
                vec: emb,
            }],
        );

        let pool = SharedInferencePool::new(
            InferencePoolConfig {
                max_concurrent_jobs: 2,
                onnx_model_path: None,
            },
            idx,
        );
        let mem_before = pool.shared_index_memory_bytes();

        // Simulate 4 concurrent multi-instance sessions querying the same Arc pool
        let mut handles = Vec::new();
        for _ in 0..4 {
            let p = Arc::clone(&pool);
            let c = card.clone();
            handles.push(tokio::spawn(async move {
                p.classify_card_128x140(&c).await.unwrap()
            }));
        }
        for h in handles {
            let _ = h.await.unwrap();
        }
        assert_eq!(pool.total_inferences(), 4);
        assert_eq!(pool.shared_index_memory_bytes(), mem_before);
        assert_eq!(pool.available_permits(), 2);
    }
}
