//! Lock-free floating point atomics.
//!
//! Parameters shared between the GUI/MIDI threads and the audio callback are
//! stored as raw bits inside `AtomicU32`/`AtomicU64`. Loads and stores use
//! `Relaxed` ordering: every value is independent and a parameter change that
//! arrives one buffer later is inaudible.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// An `f32` that can be shared between threads without locks.
#[derive(Debug, Default)]
pub struct AtomicF32(AtomicU32);

impl AtomicF32 {
    /// Create a new value.
    pub fn new(v: f32) -> Self {
        Self(AtomicU32::new(v.to_bits()))
    }
    /// Read the value.
    #[inline]
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
    /// Write the value.
    #[inline]
    pub fn set(&self, v: f32) {
        self.0.store(v.to_bits(), Ordering::Relaxed)
    }
    /// Raise the stored value to `v` if `v` is larger (used for peak meters).
    #[inline]
    pub fn fetch_max(&self, v: f32) {
        let mut cur = self.0.load(Ordering::Relaxed);
        while v > f32::from_bits(cur) {
            match self.0.compare_exchange_weak(
                cur,
                v.to_bits(),
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(x) => cur = x,
            }
        }
    }
    /// Read the value and reset it to zero (meter consumers).
    #[inline]
    pub fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0f32.to_bits(), Ordering::Relaxed))
    }
}

/// An `f64` that can be shared between threads without locks.
#[derive(Debug, Default)]
pub struct AtomicF64(AtomicU64);

impl AtomicF64 {
    /// Create a new value.
    pub fn new(v: f64) -> Self {
        Self(AtomicU64::new(v.to_bits()))
    }
    /// Read the value.
    #[inline]
    pub fn get(&self) -> f64 {
        f64::from_bits(self.0.load(Ordering::Relaxed))
    }
    /// Write the value.
    #[inline]
    pub fn set(&self, v: f64) {
        self.0.store(v.to_bits(), Ordering::Relaxed)
    }
    /// Add `v` (lock-free compare-and-swap loop; producers on other threads).
    #[inline]
    pub fn add(&self, v: f64) {
        let mut cur = self.0.load(Ordering::Relaxed);
        loop {
            let new = (f64::from_bits(cur) + v).to_bits();
            match self
                .0
                .compare_exchange_weak(cur, new, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => break,
                Err(x) => cur = x,
            }
        }
    }
    /// Read the value and reset it to zero (accumulators).
    #[inline]
    pub fn take(&self) -> f64 {
        f64::from_bits(self.0.swap(0f64.to_bits(), Ordering::Relaxed))
    }
}

/// Convenience wrapper around `AtomicBool` with relaxed ordering.
#[derive(Debug, Default)]
pub struct Flag(AtomicBool);

impl Flag {
    /// Create a new flag.
    pub fn new(v: bool) -> Self {
        Self(AtomicBool::new(v))
    }
    /// Read the flag.
    #[inline]
    pub fn get(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
    /// Write the flag.
    #[inline]
    pub fn set(&self, v: bool) {
        self.0.store(v, Ordering::Relaxed)
    }
    /// Invert the flag and return the new value.
    #[inline]
    pub fn toggle(&self) -> bool {
        !self.0.fetch_xor(true, Ordering::Relaxed)
    }
}

/// Convenience wrapper around `AtomicU32` with relaxed ordering.
#[derive(Debug, Default)]
pub struct AtomicU32Cell(AtomicU32);

impl AtomicU32Cell {
    /// Create a new cell.
    pub fn new(v: u32) -> Self {
        Self(AtomicU32::new(v))
    }
    /// Read.
    #[inline]
    pub fn get(&self) -> u32 {
        self.0.load(Ordering::Relaxed)
    }
    /// Write.
    #[inline]
    pub fn set(&self, v: u32) {
        self.0.store(v, Ordering::Relaxed)
    }
}

/// Convenience wrapper around `AtomicU64` with relaxed ordering.
#[derive(Debug, Default)]
pub struct AtomicU64Cell(AtomicU64);

impl AtomicU64Cell {
    /// Create a new cell.
    pub fn new(v: u64) -> Self {
        Self(AtomicU64::new(v))
    }
    /// Read.
    #[inline]
    pub fn get(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
    /// Write.
    #[inline]
    pub fn set(&self, v: u64) {
        self.0.store(v, Ordering::Relaxed)
    }
    /// Add and return the previous value.
    #[inline]
    pub fn add(&self, v: u64) -> u64 {
        self.0.fetch_add(v, Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f32_roundtrip_and_max() {
        let a = AtomicF32::new(0.25);
        assert_eq!(a.get(), 0.25);
        a.fetch_max(0.1);
        assert_eq!(a.get(), 0.25);
        a.fetch_max(0.7);
        assert_eq!(a.take(), 0.7);
        assert_eq!(a.get(), 0.0);
    }

    #[test]
    fn flag_toggle() {
        let f = Flag::new(false);
        assert!(f.toggle());
        assert!(!f.toggle());
    }
}
