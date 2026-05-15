/// Xorshift-64 pseudo-random number generator.
///
/// A simple, fast, and cycle-free PRNG suited for fuzzing workloads. This is not cryptographic.
pub struct Rng {
    state: u64,
}

impl Rng {
    /// Returns a random element from `slice`, or `None` if the slice is empty.
    pub fn choose<'slice, Item>(&mut self, slice: &'slice [Item]) -> Option<&'slice Item> {
        if slice.is_empty() {
            return None;
        }
        let idx = self.next_below(slice.len());
        slice.get(idx)
    }

    /// Creates a new RNG, ensuring the initial state is never zero.
    pub fn new(seed: u64) -> Self {
        Self { state: seed.wrapping_add(1) }
    }

    /// Returns a random `usize` in `[0, upper)`. Returns 0 if `upper` is 0.
    pub fn next_below(&mut self, upper: usize) -> usize {
        if upper == 0 {
            return 0;
        }
        // u64::try_from(usize) is infallible on all supported platforms (usize <= u64).
        let upper_u64 = u64::try_from(upper).unwrap_or(u64::MAX);
        // checked_rem returns None only if upper_u64 == 0, guarded above.
        let remainder = self.next_u64().checked_rem(upper_u64).unwrap_or(0);
        // remainder < upper_u64 <= usize::MAX, so the try_from is also infallible here.
        usize::try_from(remainder).unwrap_or(0)
    }

    /// Returns a random `bool`.
    pub fn next_bool(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }

    /// Returns the next pseudorandom `u64`.
    pub fn next_u64(&mut self) -> u64 {
        // XOR shift algorithm — XOR and shifts never overflow.
        let mut val = self.state;
        val ^= val.wrapping_shl(13);
        val ^= val.wrapping_shr(7);
        val ^= val.wrapping_shl(17);
        self.state = val;
        val
    }

    /// Fills `buf` with pseudorandom bytes, cycling through the 64-bit output.
    #[cfg(test)]
    pub fn fill_bytes(&mut self, buf: &mut [u8]) {
        for byte in buf.iter_mut() {
            #[allow(clippy::cast_possible_truncation, reason = "truncation to u8 is the goal here")]
            let val = self.next_u64() as u8;
            *byte = val;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Rng;

    #[test]
    fn test_next_below_never_exceeds_upper() {
        let mut rng = Rng::new(12_345);
        for upper in [1_usize, 2, 7, 100, 256, 1000] {
            for _ in 0_u32..200_u32 {
                let val = rng.next_below(upper);
                assert!(val < upper, "next_below({upper}) returned {val}");
            }
        }
    }

    #[test]
    fn test_next_below_zero_returns_zero() {
        let mut rng = Rng::new(42);
        assert_eq!(rng.next_below(0), 0);
    }

    #[test]
    fn test_fill_bytes() {
        let mut rng = Rng::new(99);
        let mut buf = [0_u8; 8];
        rng.fill_bytes(&mut buf);
        // The buffer should be modified (probability of all-zeros is negligible).
        assert_ne!(buf, [0_u8; 8]);
    }
}
