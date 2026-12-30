pub mod configurator;

/// Builder of SPI commands for TCAN455x
pub struct TCAN455xController {}

impl TCAN455xController {

    const WRITE_B_FL: u8 = 0x61;
    const READ_B_FL: u8 = 0x41;

    /// Length of an opcode, address, and word-length field
    pub(crate) const HEADER_SIZE: usize = 4;

    /// Maximum number of words in a single command. (The length field is 8 bits, and 0 means 256 words.)
    pub(crate) const MAX_WORDS: usize = 255;

    pub(crate) fn generate_write_command(addr: u16, data: &[u32]) -> Vec<u8> {
        debug_assert!(!data.is_empty() && data.len() <= Self::MAX_WORDS);

        let mut command: Vec<u8> = Vec::with_capacity(Self::HEADER_SIZE + 4 * data.len());
        command.push(Self::WRITE_B_FL);
        command.extend(addr.to_be_bytes());
        command.push(data.len() as u8);
        command.extend(data.iter().flat_map(|word| word.to_be_bytes()));
        command
    }

    /// The command is followed by zero padding in order to send sclk for extracting all MISO data.
    pub(crate) fn generate_read_command(addr: u16, len: usize) -> Vec<u8> {
        debug_assert!(len != 0 && len <= Self::MAX_WORDS);

        let mut command: Vec<u8> = Vec::with_capacity(Self::HEADER_SIZE + 4 * len);
        command.push(Self::READ_B_FL);
        command.extend(addr.to_be_bytes());
        command.push(len as u8);
        command.resize(Self::HEADER_SIZE + 4 * len, 0);
        command
    }
}
