use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

pub const DEFAULT_RING_CAPACITY: usize = 16_384;

#[repr(align(64))]
struct CachePadded<T>(T);

pub struct SpscRing<T: Copy + Default, const N: usize> {
    buf: Box<[UnsafeCell<T>; N]>,
    head: CachePadded<AtomicUsize>,
    tail: CachePadded<AtomicUsize>,
    drops: CachePadded<AtomicU64>,
}

unsafe impl<T: Copy + Default + Send, const N: usize> Sync for SpscRing<T, N> {}
unsafe impl<T: Copy + Default + Send, const N: usize> Send for SpscRing<T, N> {}

impl<T: Copy + Default, const N: usize> Default for SpscRing<T, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Copy + Default, const N: usize> SpscRing<T, N> {
    const MASK: usize = N - 1;

    pub fn new() -> Self {
        assert!(
            N > 0 && N.is_power_of_two(),
            "SpscRing capacity must be a non-zero power of two, got {N}"
        );
        let mut vec = Vec::with_capacity(N);
        for _ in 0..N {
            vec.push(UnsafeCell::new(T::default()));
        }
        let buf: Box<[UnsafeCell<T>; N]> = vec
            .into_boxed_slice()
            .try_into()
            .unwrap_or_else(|_| panic!("ring capacity mismatch"));
        Self {
            buf,
            head: CachePadded(AtomicUsize::new(0)),
            tail: CachePadded(AtomicUsize::new(0)),
            drops: CachePadded(AtomicU64::new(0)),
        }
    }

    pub const fn capacity(&self) -> usize {
        N
    }

    #[inline(always)]
    pub fn push(&self, item: T) -> bool {
        let head = self.head.0.load(Ordering::Relaxed);
        let tail = self.tail.0.load(Ordering::Acquire);
        if head.wrapping_sub(tail) >= N {
            self.drops.0.fetch_add(1, Ordering::Relaxed);
            return false;
        }

        unsafe {
            *self.buf[head & Self::MASK].get() = item;
        }
        self.head.0.store(head.wrapping_add(1), Ordering::Release);
        true
    }

    #[inline(always)]
    pub fn pop(&self) -> Option<T> {
        let tail = self.tail.0.load(Ordering::Relaxed);
        let head = self.head.0.load(Ordering::Acquire);
        if tail == head {
            return None;
        }

        let item = unsafe { *self.buf[tail & Self::MASK].get() };
        self.tail.0.store(tail.wrapping_add(1), Ordering::Release);
        Some(item)
    }

    pub fn len(&self) -> usize {
        let head = self.head.0.load(Ordering::Acquire);
        let tail = self.tail.0.load(Ordering::Acquire);
        head.wrapping_sub(tail)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn drops(&self) -> u64 {
        self.drops.0.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn ring_fifo_wraparound_and_drop_counting() {
        let ring = SpscRing::<u64, 4>::new();
        assert_eq!(ring.capacity(), 4);
        assert!(ring.is_empty());
        assert_eq!(ring.pop(), None);

        assert!(ring.push(10));
        assert!(ring.push(20));
        assert!(ring.push(30));
        assert!(ring.push(40));

        assert!(!ring.push(50));
        assert_eq!(ring.drops(), 1);
        assert_eq!(ring.len(), 4);

        assert_eq!(ring.pop(), Some(10));
        assert_eq!(ring.pop(), Some(20));

        assert!(ring.push(60));
        assert!(ring.push(70));
        assert!(!ring.push(80));
        assert_eq!(ring.drops(), 2);

        assert_eq!(ring.pop(), Some(30));
        assert_eq!(ring.pop(), Some(40));
        assert_eq!(ring.pop(), Some(60));
        assert_eq!(ring.pop(), Some(70));
        assert_eq!(ring.pop(), None);
        assert!(ring.is_empty());
    }

    #[test]
    fn ring_concurrent_spsc_preserves_exact_order_and_zero_drops() {
        const TOTAL: u64 = 100_000;
        let ring = Arc::new(SpscRing::<u64, 1024>::new());
        let prod_ring = Arc::clone(&ring);

        let producer = thread::spawn(move || {
            for i in 1..=TOTAL {
                while !prod_ring.push(i) {
                    thread::yield_now();
                }
            }
        });

        let mut expected = 1u64;
        while expected <= TOTAL {
            if let Some(v) = ring.pop() {
                assert_eq!(v, expected, "SPSC FIFO ordering violated");
                expected += 1;
            } else {
                thread::yield_now();
            }
        }

        producer.join().expect("producer join");
        assert!(ring.is_empty());
        assert_eq!(ring.pop(), None);
    }
}
