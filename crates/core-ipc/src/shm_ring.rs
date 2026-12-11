//! Triple-buffered OS shared memory RGBA texture ring (`EPHRGBA1`, `T1-10`).
//!
//! Layout (`ipc-and-plugin-abi.md` §2):
//! - 64-byte aligned `SharedMemoryHeader` (`magic = b"EPHRGBA1"`, dimensions, `slot_count = 3`,
//!   `latest_slot: AtomicU32`, `frame_seq: AtomicU64`)
//! - 3 contiguous RGBA8888 frame slots (`width * height * 4` bytes each)
//! - Lock-free `Acquire`/`Release` slot handoff; zero frame copy when `subscribers == 0`.

use crate::protocol::IpcError;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// Magic signature identifying an Ephemeris RGBA shared memory texture ring.
pub const SHM_MAGIC: [u8; 8] = *b"EPHRGBA1";
/// Fixed triple-buffered slot count to eliminate tearing without mutexes.
pub const SHM_SLOT_COUNT: u32 = 3;
/// Header size in bytes (64-byte cacheline aligned).
pub const SHM_HEADER_SIZE: usize = 64;

/// 64-byte aligned shared memory ring header mapped at byte offset 0.
#[repr(C, align(64))]
pub struct SharedMemoryHeader {
    pub magic: [u8; 8],
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub slot_count: u32,
    pub latest_slot: AtomicU32,
    pub flags: AtomicU32,
    pub frame_seq: AtomicU64,
    pub reserved: [u8; 24],
}

const _: () = assert!(std::mem::size_of::<SharedMemoryHeader>() == SHM_HEADER_SIZE);

/// Descriptor returned to preview subscribers (e.g. Flutter `core-bridge`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShmRingInfo {
    pub shm_name: String,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub slot_count: u32,
}

/// Computes total mapping byte length for a triple-buffered RGBA ring.
pub fn compute_ring_bytes(width: u32, height: u32) -> Result<usize, IpcError> {
    let slot_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| IpcError::SharedMemory("frame dimensions overflow".into()))?;
    let total = slot_bytes
        .checked_mul(SHM_SLOT_COUNT as usize)
        .and_then(|s| s.checked_add(SHM_HEADER_SIZE))
        .ok_or_else(|| IpcError::SharedMemory("shared memory ring size overflow".into()))?;
    Ok(total)
}

/// Builds the platform-native OS shared memory object name for a session.
pub fn format_shm_name(session_id: &str) -> String {
    let sanitized: String = session_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    #[cfg(windows)]
    {
        format!(r"Local\ephemeris_shm_{sanitized}")
    }
    #[cfg(unix)]
    {
        format!("/ephemeris_shm_{sanitized}")
    }
}

#[cfg(unix)]
mod os_shm {
    use super::*;
    use std::ffi::CString;

    pub struct Mapping {
        ptr: *mut u8,
        len: usize,
        name: CString,
        owner: bool,
    }

    // SAFETY: Shared memory region is synchronized via atomic Acquire/Release header fields
    // and single-writer / multi-reader triple-buffered slots.
    unsafe impl Send for Mapping {}
    unsafe impl Sync for Mapping {}

    impl Mapping {
        pub fn create(name: &str, len: usize) -> Result<Self, IpcError> {
            let cname = CString::new(name)
                .map_err(|_| IpcError::SharedMemory("invalid NUL in shm name".into()))?;
            // SAFETY: Standard POSIX shm_open / ftruncate / mmap with validated length.
            unsafe {
                let fd = libc::shm_open(cname.as_ptr(), libc::O_CREAT | libc::O_RDWR, 0o600);
                if fd < 0 {
                    return Err(IpcError::SharedMemory(format!(
                        "shm_open create failed for {name}: {}",
                        std::io::Error::last_os_error()
                    )));
                }
                if libc::ftruncate(fd, len as libc::off_t) != 0 {
                    let err = std::io::Error::last_os_error();
                    libc::close(fd);
                    libc::shm_unlink(cname.as_ptr());
                    return Err(IpcError::SharedMemory(format!(
                        "ftruncate failed for {name}: {err}"
                    )));
                }
                let ptr = libc::mmap(
                    std::ptr::null_mut(),
                    len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    fd,
                    0,
                );
                libc::close(fd);
                if ptr == libc::MAP_FAILED {
                    let err = std::io::Error::last_os_error();
                    libc::shm_unlink(cname.as_ptr());
                    return Err(IpcError::SharedMemory(format!("mmap failed: {err}")));
                }
                Ok(Self {
                    ptr: ptr as *mut u8,
                    len,
                    name: cname,
                    owner: true,
                })
            }
        }

        pub fn open_readonly(name: &str, min_len: usize) -> Result<Self, IpcError> {
            let cname = CString::new(name)
                .map_err(|_| IpcError::SharedMemory("invalid NUL in shm name".into()))?;
            // SAFETY: Standard POSIX shm_open / fstat / mmap read-only.
            unsafe {
                let fd = libc::shm_open(cname.as_ptr(), libc::O_RDONLY, 0);
                if fd < 0 {
                    return Err(IpcError::SharedMemory(format!(
                        "shm_open read failed for {name}: {}",
                        std::io::Error::last_os_error()
                    )));
                }
                let mut stat: libc::stat = std::mem::zeroed();
                if libc::fstat(fd, &mut stat) != 0 {
                    let err = std::io::Error::last_os_error();
                    libc::close(fd);
                    return Err(IpcError::SharedMemory(format!("fstat failed: {err}")));
                }
                let len = stat.st_size as usize;
                if len < min_len {
                    libc::close(fd);
                    return Err(IpcError::SharedMemory(format!(
                        "shm object too small: {len} < {min_len}"
                    )));
                }
                let ptr = libc::mmap(
                    std::ptr::null_mut(),
                    len,
                    libc::PROT_READ,
                    libc::MAP_SHARED,
                    fd,
                    0,
                );
                libc::close(fd);
                if ptr == libc::MAP_FAILED {
                    return Err(IpcError::SharedMemory(format!(
                        "mmap read failed: {}",
                        std::io::Error::last_os_error()
                    )));
                }
                Ok(Self {
                    ptr: ptr as *mut u8,
                    len,
                    name: cname,
                    owner: false,
                })
            }
        }

        pub fn as_ptr(&self) -> *const u8 {
            self.ptr
        }

        pub fn as_mut_ptr(&mut self) -> *mut u8 {
            self.ptr
        }

        pub fn len(&self) -> usize {
            self.len
        }
    }

    impl Drop for Mapping {
        fn drop(&mut self) {
            unsafe {
                libc::munmap(self.ptr as *mut libc::c_void, self.len);
                if self.owner {
                    libc::shm_unlink(self.name.as_ptr());
                }
            }
        }
    }
}

#[cfg(windows)]
mod os_shm {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_ALL_ACCESS,
        FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
    };

    pub struct Mapping {
        handle: HANDLE,
        ptr: *mut u8,
        len: usize,
    }

    unsafe impl Send for Mapping {}
    unsafe impl Sync for Mapping {}

    impl Mapping {
        pub fn create(name: &str, len: usize) -> Result<Self, IpcError> {
            let wide: Vec<u16> = OsStr::new(name)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let high = ((len as u64) >> 32) as u32;
            let low = (len as u64 & 0xFFFF_FFFF) as u32;
            unsafe {
                let handle = CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    std::ptr::null(),
                    PAGE_READWRITE,
                    high,
                    low,
                    wide.as_ptr(),
                );
                if handle.is_null() {
                    return Err(IpcError::SharedMemory(format!(
                        "CreateFileMappingW failed for {name}"
                    )));
                }
                let view = MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, len);
                if view.Value.is_null() {
                    CloseHandle(handle);
                    return Err(IpcError::SharedMemory("MapViewOfFile failed".into()));
                }
                Ok(Self {
                    handle,
                    ptr: view.Value as *mut u8,
                    len,
                })
            }
        }

        pub fn open_readonly(name: &str, len: usize) -> Result<Self, IpcError> {
            let wide: Vec<u16> = OsStr::new(name)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            unsafe {
                let handle = OpenFileMappingW(FILE_MAP_READ, 0, wide.as_ptr());
                if handle.is_null() {
                    return Err(IpcError::SharedMemory(format!(
                        "OpenFileMappingW failed for {name}"
                    )));
                }
                let view = MapViewOfFile(handle, FILE_MAP_READ, 0, 0, len);
                if view.Value.is_null() {
                    CloseHandle(handle);
                    return Err(IpcError::SharedMemory("MapViewOfFile read failed".into()));
                }
                Ok(Self {
                    handle,
                    ptr: view.Value as *mut u8,
                    len,
                })
            }
        }

        pub fn as_ptr(&self) -> *const u8 {
            self.ptr
        }

        pub fn as_mut_ptr(&mut self) -> *mut u8 {
            self.ptr
        }

        pub fn len(&self) -> usize {
            self.len
        }
    }

    impl Drop for Mapping {
        fn drop(&mut self) {
            unsafe {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                    Value: self.ptr as *mut std::ffi::c_void,
                });
                CloseHandle(self.handle);
            }
        }
    }
}

/// Producer side of the triple-buffered RGBA shared memory ring (owned by `ephemerisd`).
pub struct ShmRingWriter {
    shm_name: String,
    width: u32,
    height: u32,
    stride: u32,
    slot_bytes: usize,
    mapping: os_shm::Mapping,
    subscribers: AtomicUsize,
}

impl ShmRingWriter {
    /// Allocates and initializes a new triple-buffered RGBA shared memory ring.
    pub fn create(shm_name: impl Into<String>, width: u32, height: u32) -> Result<Self, IpcError> {
        let shm_name = shm_name.into();
        let total = compute_ring_bytes(width, height)?;
        let slot_bytes = (width as usize) * (height as usize) * 4;
        let stride = width * 4;
        let mut mapping = os_shm::Mapping::create(&shm_name, total)?;

        // SAFETY: Mapping is freshly created, at least SHM_HEADER_SIZE bytes, and page-aligned (>= 64).
        unsafe {
            std::ptr::write_bytes(mapping.as_mut_ptr(), 0, SHM_HEADER_SIZE);
            let hdr = &mut *(mapping.as_mut_ptr() as *mut SharedMemoryHeader);
            hdr.magic = SHM_MAGIC;
            hdr.width = width;
            hdr.height = height;
            hdr.stride = stride;
            hdr.slot_count = SHM_SLOT_COUNT;
            hdr.latest_slot = AtomicU32::new(0);
            hdr.flags = AtomicU32::new(0);
            hdr.frame_seq = AtomicU64::new(0);
        }

        Ok(Self {
            shm_name,
            width,
            height,
            stride,
            slot_bytes,
            mapping,
            subscribers: AtomicUsize::new(0),
        })
    }

    pub fn info(&self) -> ShmRingInfo {
        ShmRingInfo {
            shm_name: self.shm_name.clone(),
            width: self.width,
            height: self.height,
            stride: self.stride,
            slot_count: SHM_SLOT_COUNT,
        }
    }

    pub fn add_subscriber(&self) -> usize {
        self.subscribers.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn remove_subscriber(&self) -> usize {
        let mut cur = self.subscribers.load(Ordering::Acquire);
        loop {
            if cur == 0 {
                return 0;
            }
            match self.subscribers.compare_exchange_weak(
                cur,
                cur - 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return cur - 1,
                Err(actual) => cur = actual,
            }
        }
    }

    pub fn subscriber_count(&self) -> usize {
        self.subscribers.load(Ordering::Acquire)
    }

    /// Writes an RGBA8888 frame ONLY if at least one preview subscriber is active (`zero-copy when idle`).
    /// Returns `Ok(Some((slot_index, frame_seq)))` if written, or `Ok(None)` when skipped due to 0 subscribers.
    pub fn write_frame_if_subscribed(
        &mut self,
        rgba: &[u8],
    ) -> Result<Option<(u32, u64)>, IpcError> {
        if self.subscriber_count() == 0 {
            return Ok(None);
        }
        self.write_frame_unconditional(rgba).map(Some)
    }

    /// Writes an RGBA8888 frame into `(latest_slot + 1) % 3` and publishes it with `Ordering::Release`.
    pub fn write_frame_unconditional(&mut self, rgba: &[u8]) -> Result<(u32, u64), IpcError> {
        if rgba.len() != self.slot_bytes {
            return Err(IpcError::SharedMemory(format!(
                "RGBA frame size mismatch: expected {}, got {}",
                self.slot_bytes,
                rgba.len()
            )));
        }

        let (next_slot, next_seq) = {
            let hdr = self.header();
            let cur_slot = hdr.latest_slot.load(Ordering::Relaxed);
            let cur_seq = hdr.frame_seq.load(Ordering::Relaxed);
            let next_slot = if cur_seq == 0 {
                0
            } else {
                (cur_slot + 1) % SHM_SLOT_COUNT
            };
            (next_slot, cur_seq + 1)
        };

        let offset = SHM_HEADER_SIZE + (next_slot as usize) * self.slot_bytes;
        // SAFETY: `offset + slot_bytes <= mapping.len()`, and `next_slot` is not the currently published slot.
        unsafe {
            let dst = self.mapping.as_mut_ptr().add(offset);
            std::ptr::copy_nonoverlapping(rgba.as_ptr(), dst, self.slot_bytes);
        }

        // Release-publish the completed slot index and monotonic frame sequence.
        let hdr = self.header();
        hdr.latest_slot.store(next_slot, Ordering::Release);
        hdr.frame_seq.store(next_seq, Ordering::Release);

        Ok((next_slot, next_seq))
    }

    fn header(&self) -> &SharedMemoryHeader {
        // SAFETY: Mapping starts with a valid 64-byte aligned SharedMemoryHeader.
        unsafe { &*(self.mapping.as_ptr() as *const SharedMemoryHeader) }
    }
}

/// Consumer side of the triple-buffered RGBA shared memory ring (used by Flutter `core-bridge`).
pub struct ShmRingReader {
    info: ShmRingInfo,
    slot_bytes: usize,
    mapping: os_shm::Mapping,
}

impl ShmRingReader {
    /// Opens an existing shared memory ring by name and validates its `EPHRGBA1` header.
    pub fn open(shm_name: &str, width: u32, height: u32) -> Result<Self, IpcError> {
        let total = compute_ring_bytes(width, height)?;
        let mapping = os_shm::Mapping::open_readonly(shm_name, total)?;

        // SAFETY: Mapping is verified to be at least `total` bytes and page-aligned.
        let hdr = unsafe { &*(mapping.as_ptr() as *const SharedMemoryHeader) };
        if hdr.magic != SHM_MAGIC {
            return Err(IpcError::SharedMemory(
                "invalid shared memory magic (expected EPHRGBA1)".into(),
            ));
        }
        if hdr.width != width || hdr.height != height || hdr.slot_count != SHM_SLOT_COUNT {
            return Err(IpcError::SharedMemory(format!(
                "header geometry mismatch: expected {width}x{height}x{SHM_SLOT_COUNT}, got {}x{}x{}",
                hdr.width, hdr.height, hdr.slot_count
            )));
        }

        let slot_bytes = (hdr.width as usize) * (hdr.height as usize) * 4;
        if mapping.len() < SHM_HEADER_SIZE + slot_bytes * (SHM_SLOT_COUNT as usize) {
            return Err(IpcError::SharedMemory(
                "mapped region smaller than ring slots".into(),
            ));
        }

        Ok(Self {
            info: ShmRingInfo {
                shm_name: shm_name.to_owned(),
                width: hdr.width,
                height: hdr.height,
                stride: hdr.stride,
                slot_count: hdr.slot_count,
            },
            slot_bytes,
            mapping,
        })
    }

    pub fn info(&self) -> &ShmRingInfo {
        &self.info
    }

    /// Zero-copy view of the latest published slot using `Ordering::Acquire`.
    /// Returns `(slot_index, frame_seq, &[u8])`.
    pub fn latest_frame_slice(&self) -> (u32, u64, &[u8]) {
        let hdr = self.header();
        let seq = hdr.frame_seq.load(Ordering::Acquire);
        let slot = hdr.latest_slot.load(Ordering::Acquire) % SHM_SLOT_COUNT;
        let offset = SHM_HEADER_SIZE + (slot as usize) * self.slot_bytes;
        // SAFETY: offset + slot_bytes is bounds-checked in `open()`.
        let slice = unsafe {
            std::slice::from_raw_parts(self.mapping.as_ptr().add(offset), self.slot_bytes)
        };
        (slot, seq, slice)
    }

    fn header(&self) -> &SharedMemoryHeader {
        unsafe { &*(self.mapping.as_ptr() as *const SharedMemoryHeader) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triple_buffered_shm_ring_skips_when_idle_and_transfers_when_subscribed() {
        let name = format_shm_name(&format!("unit_{}", std::process::id()));
        let mut writer = ShmRingWriter::create(&name, 64, 32).unwrap();
        let frame_a = vec![0xAAu8; 64 * 32 * 4];
        let frame_b = vec![0x55u8; 64 * 32 * 4];
        let frame_c = vec![0x11u8; 64 * 32 * 4];
        let frame_d = vec![0x99u8; 64 * 32 * 4];

        // Zero subscribers => zero frame copy!
        assert!(writer
            .write_frame_if_subscribed(&frame_a)
            .unwrap()
            .is_none());

        writer.add_subscriber();
        let reader = ShmRingReader::open(&name, 64, 32).unwrap();

        let (slot1, seq1) = writer.write_frame_if_subscribed(&frame_a).unwrap().unwrap();
        assert_eq!((slot1, seq1), (0, 1));
        let (rslot, rseq, rslice) = reader.latest_frame_slice();
        assert_eq!((rslot, rseq), (0, 1));
        assert_eq!(rslice[0], 0xAA);

        let (slot2, seq2) = writer.write_frame_if_subscribed(&frame_b).unwrap().unwrap();
        assert_eq!((slot2, seq2), (1, 2));
        let (slot3, seq3) = writer.write_frame_if_subscribed(&frame_c).unwrap().unwrap();
        assert_eq!((slot3, seq3), (2, 3));
        // Wraps cleanly back to slot 0 on frame 4
        let (slot4, seq4) = writer.write_frame_if_subscribed(&frame_d).unwrap().unwrap();
        assert_eq!((slot4, seq4), (0, 4));

        let (rslot, rseq, rslice) = reader.latest_frame_slice();
        assert_eq!((rslot, rseq), (0, 4));
        assert_eq!(rslice[0], 0x99);
        assert_eq!(rslice.len(), 64 * 32 * 4);

        // Unsubscribing restores zero-copy idle behavior
        assert_eq!(writer.remove_subscriber(), 0);
        assert!(writer
            .write_frame_if_subscribed(&frame_a)
            .unwrap()
            .is_none());
    }
}
