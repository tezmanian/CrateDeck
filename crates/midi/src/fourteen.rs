//! 14-bit controls: MSB on CC n, LSB on CC 32 + n (or as the mapping says).
//! The value is only taken when the pair is complete, so a fader never
//! jumps by the coarse step between the two messages.

/// Pending halves of one 14-bit control.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Pair {
    msb: Option<u8>,
    lsb: Option<u8>,
}

impl Pair {
    /// The high 7 bits arrived. Returns the value 0..1 if the pair is
    /// complete.
    pub fn msb(&mut self, v: u8) -> Option<f32> {
        self.msb = Some(v & 0x7F);
        self.take()
    }

    /// The low 7 bits arrived.
    pub fn lsb(&mut self, v: u8) -> Option<f32> {
        self.lsb = Some(v & 0x7F);
        self.take()
    }

    fn take(&mut self) -> Option<f32> {
        let (m, l) = (self.msb?, self.lsb?);
        self.msb = None;
        self.lsb = None;
        Some(((m as u16) << 7 | l as u16) as f32 / 16383.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_only_from_a_complete_pair_in_any_order() {
        let mut p = Pair::default();
        assert_eq!(p.msb(64), None);
        let v = p.lsb(0).unwrap();
        assert!((v - 8192.0 / 16383.0).abs() < 1e-6);
        assert_eq!(p.lsb(127), None, "a new pair starts");
        assert_eq!(p.msb(127), Some(1.0));
        assert_eq!(p.msb(0), None);
        assert_eq!(p.lsb(0), Some(0.0));
    }
}
