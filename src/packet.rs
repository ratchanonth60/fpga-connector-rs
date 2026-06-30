//! Host-side packet protocol for the Basys 3 FPGA thruster controller.

use zerocopy::little_endian::U16;
use zerocopy::{FromBytes, Immutable, IntoBytes, KnownLayout};

pub const MAX_DURATION: u16 = 1000;

/// Wire layout, exactly 11 bytes (`repr(C, packed)` → no padding). Maps 1:1 to
/// PKT_PARSER.vhd. zerocopy gives us the byte view without manual shuffling.
#[repr(C, packed)]
#[derive(IntoBytes, FromBytes, Immutable, KnownLayout)]
struct Wire {
    header: u8,    // 0xAA sync
    flags: u8,     // bit0 = damper
    thr: [U16; 4], // thruster durations, little-endian
    checksum: u8,  // XOR of bytes 1..=9
}

const _: () = assert!(core::mem::size_of::<Wire>() == 11);

pub struct Packet {
    pub damper: bool,
    pub thrusters: [u16; 4],
}

impl Packet {
    /// 11-byte little-endian packet. See README "Packet Format".
    ///
    /// Checksum = XOR of bytes[1..=9] (flags + the four LE thruster words),
    /// inclusive of offset 9 (T3 high byte). FPGA must XOR the same range.
    pub fn encode(&self) -> [u8; 11] {
        let mut w = Wire {
            header: 0xAA,
            flags: self.damper as u8,
            thr: self.thrusters.map(|t| U16::new(t.min(MAX_DURATION))),
            checksum: 0,
        };
        w.checksum = w.as_bytes()[1..=9].iter().fold(0u8, |acc, &x| acc ^ x);
        w.as_bytes().try_into().unwrap()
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
