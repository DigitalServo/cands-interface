/// CAN frame received from the bus
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanFrame {
    /// 29-bit ID if `extended`, otherwise 11-bit ID
    pub id: u32,
    pub extended: bool,
    pub data: Vec<u8>,
}

/// Maximum data length of a CAN FD frame
pub const MAX_DATA_LENGTH: usize = 64;

const DLC_TO_DLEN: [usize; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 12, 16, 20, 24, 32, 48, 64];

pub(crate) fn dlc_to_dlen(dlc: u32, is_fd: bool) -> usize {
    let dlen: usize = DLC_TO_DLEN[(dlc & 0x0f) as usize];
    if is_fd { dlen } else { dlen.min(8) }
}

/// The smallest DLC whose data length is not less than `dlen`
pub(crate) fn dlen_to_dlc(dlen: usize) -> Option<u32> {
    DLC_TO_DLEN.iter().position(|&x| x >= dlen).map(|x| x as u32)
}
