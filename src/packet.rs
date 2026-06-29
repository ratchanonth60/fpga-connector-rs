//! Host-side packet protocol for the Basys 3 FPGA thruster controller.

pub const MAX_DURATION: u16 = 1000;

pub struct Packet {
    pub damper: bool,
    pub thrusters: [u16; 4],
}

impl Packet {
    /// 11-byte little-endian packet. See README "Packet Format".
    ///
    /// Checksum = XOR of bytes[1..=9] (inclusive of offset 9, the T3 high
    /// byte). FPGA side must XOR offsets 1 through 9 inclusive to match.
    pub fn encode(&self) -> [u8; 11] {
        let mut b = [0u8; 11];
        b[0] = 0xAA; // sync header
        b[1] = if self.damper { 0x01 } else { 0x00 }; // flags: bit0 = damper
        for (i, &t) in self.thrusters.iter().enumerate() {
            let v = t.min(MAX_DURATION).to_le_bytes();
            b[2 + i * 2] = v[0];
            b[2 + i * 2 + 1] = v[1];
        }
        b[10] = b[1..=9].iter().fold(0u8, |acc, &x| acc ^ x);
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readme_vector() {
        // T0=500ms, T1..T3=0, damper=open.
        // Checksum = 0x01 ^ 0xF4 ^ 0x01 = 0xF4 (the two 0x01 bytes cancel).
        // README's worked example printed 0xF5 — hand-calc bug; 0xF4 is the
        // spec-correct value (XOR of offsets 1..=9).
        let p = Packet {
            damper: true,
            thrusters: [500, 0, 0, 0],
        };
        assert_eq!(p.encode(), [0xAA, 0x01, 0xF4, 0x01, 0, 0, 0, 0, 0, 0, 0xF4]);
    }

    #[test]
    fn clamps_over_max() {
        let p = Packet {
            damper: false,
            thrusters: [9999, 0, 0, 0],
        };
        // 1000 = 0x03E8 LE → E8 03
        let e = p.encode();
        assert_eq!(&e[2..4], &[0xE8, 0x03]);
    }
}
