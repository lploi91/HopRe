//! Gói ICMP Echo Request. ICMPv6 dùng cùng cách sắp xếp, chỉ khác số loại.

pub const PACKET_LEN: usize = 40;

/// Kernel tự điền ICMP id và tổng kiểm. Hai byte ngay sau số thứ tự bù trừ cho nó, nên tổng kiểm
/// của mọi gói bằng nhau và router chia tải theo luồng luôn đưa chúng đi cùng một đường.
pub fn echo_request(kind: u8, seq: u16) -> [u8; PACKET_LEN] {
    let mut packet = [0; PACKET_LEN];
    packet[0] = kind;
    packet[6..8].copy_from_slice(&seq.to_be_bytes());
    packet[8..10].copy_from_slice(&(!seq).to_be_bytes());
    packet
}

pub fn sequence(icmp: &[u8]) -> Option<u16> {
    let bytes = icmp.get(6..8)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tổng kiểm RFC 1071, tính như kernel sau khi nó điền ICMP id.
    fn checksum(packet: &[u8], id: u16) -> u16 {
        let mut bytes = packet.to_vec();
        bytes[4..6].copy_from_slice(&id.to_be_bytes());
        let mut sum: u32 = bytes.chunks(2).map(|c| u32::from(u16::from_be_bytes([c[0], c[1]]))).sum();
        while sum > 0xffff {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        !(sum as u16)
    }

    #[test]
    fn checksum_is_the_same_for_every_sequence() {
        let expected = checksum(&echo_request(8, 0), 0x1234);
        for seq in [1, 255, 256, 65534, 65535] {
            assert_eq!(checksum(&echo_request(8, seq), 0x1234), expected, "seq {seq}");
        }
    }

    #[test]
    fn sequence_reads_back() {
        assert_eq!(sequence(&echo_request(8, 0xabcd)), Some(0xabcd));
        assert_eq!(sequence(&[8, 0, 0]), None);
    }
}
