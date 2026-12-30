#[cfg(any(feature="raspberrypi", feature="raspberrypi_cm"))]
mod raspberrypi;

#[cfg(test)]
mod tests;

use std::{thread, time::{Duration, Instant}};

use crate::device_driver::{DefaultDriver, TCAN455xDriver};
use crate::frame::{dlc_to_dlen, dlen_to_dlc, CanFrame, MAX_DATA_LENGTH};
use crate::tcan4550::{
    controller::{configurator::mram::*, TCAN455xController},
    id_filter::{SIDConfig, XIDConfig},
    register::*,
};
use crate::{Error, Result};

/// Time limit for TCAN455x to accept a change of its configuration
const CONFIG_TIMEOUT: Duration = Duration::from_millis(100);
/// Time limit to wait for a room in the Tx FIFO
const TX_TIMEOUT: Duration = Duration::from_millis(50);
const POLLING_INTERVAL: Duration = Duration::from_micros(500);

const MRAM_SIZE: usize = 2048;

// Bit fields of Tx/Rx elements on MRAM
const ELEMENT_XTD: u32 = 1 << 30;
const ELEMENT_EXT_ID_MASK: u32 = 0x1FFF_FFFF;
const ELEMENT_STD_ID_OFFSET: u32 = 18;
const ELEMENT_STD_ID_MASK: u32 = 0x7FF;
const ELEMENT_DLC_OFFSET: u32 = 16;
const ELEMENT_BRS: u32 = 1 << 20;
const ELEMENT_FDF: u32 = 1 << 21;
const ELEMENT_EFC: u32 = 1 << 23;
const ELEMENT_MM: u32 = 1 << 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OperationMode {
    Normal,
    Standby,
    Sleep,
}

/// CAN Tranceiver
pub struct TCAN455xTranceiver<D: TCAN455xDriver = DefaultDriver> {
    driver: D,
    /// Interrupt flags have been cleared, but the Rx FIFOs have not been read out yet.
    rx_pending: bool,
}

#[cfg(any(feature="usb-ftdi", feature="raspberrypi", feature="raspberrypi_cm"))]
impl TCAN455xTranceiver {
    /// Open the device selected by a cargo feature.
    pub fn new() -> Result<Self> {
        Ok(Self::with_driver(DefaultDriver::new()?))
    }
}

/// Register access
impl<D: TCAN455xDriver> TCAN455xTranceiver<D> {

    pub fn with_driver(driver: D) -> Self {
        Self { driver, rx_pending: false }
    }

    fn write_command(&mut self, command: &[u8]) -> Result<()> {
        self.driver.write(command).map_err(Error::Bus)
    }

    /// Write consecutive registers.
    pub fn write_registers(&mut self, addr: u16, data: &[u32]) -> Result<()> {
        if data.is_empty() || data.len() > TCAN455xController::MAX_WORDS {
            return Err(Error::InvalidArgument("number of registers"));
        }
        self.write_command(&TCAN455xController::generate_write_command(addr, data))
    }

    pub fn write_register(&mut self, addr: u16, data: u32) -> Result<()> {
        self.write_registers(addr, &[data])
    }

    /// Read consecutive registers.
    pub fn read_registers(&mut self, addr: u16, len: usize) -> Result<Vec<u32>> {
        if len == 0 || len > TCAN455xController::MAX_WORDS {
            return Err(Error::InvalidArgument("number of registers"));
        }

        let mut buffer: Vec<u8> = TCAN455xController::generate_read_command(addr, len);
        self.driver.transfer_in_place(&mut buffer).map_err(Error::Bus)?;

        Ok(buffer[TCAN455xController::HEADER_SIZE..]
            .chunks_exact(4)
            .map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]]))
            .collect())
    }

    pub fn read_register(&mut self, addr: u16) -> Result<u32> {
        Ok(self.read_registers(addr, 1)?[0])
    }

    pub fn read_spi_status(&mut self) -> Result<u32> {
        self.read_register(REG_SPI_STATUS)
    }

    pub fn read_device_irq(&mut self) -> Result<u32> {
        self.read_register(REG_DEV_IR)
    }

    /// Device ID, e.g., "TCAN4550"
    pub fn get_device_id(&mut self) -> Result<String> {
        let id: Vec<u8> = self.read_registers(REG_SPI_DEVICE_ID0, 2)?
            .into_iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        Ok(String::from_utf8_lossy(&id).to_string())
    }
}

/// Initialization
impl<D: TCAN455xDriver> TCAN455xTranceiver<D> {

    pub fn setup(&mut self, sidf: &[SIDConfig], xidf: &[XIDConfig]) -> Result<()> {

        if sidf.len() > MRAMCONFIG_NUMOFELEMENTS_SID as usize {
            return Err(Error::InvalidArgument("too many SID filters"));
        }
        if xidf.len() > MRAMCONFIG_NUMOFELEMENTS_XID as usize {
            return Err(Error::InvalidArgument("too many XID filters"));
        }

        fn at(step: &'static str) -> impl FnOnce(Error) -> Error {
            move |e| Error::Setup { step, source: Box::new(e) }
        }

        self.rx_pending = false;

        self.reset().map_err(at("reset"))?;
        self.check_device_id().map_err(at("check device ID"))?;
        self.switch_operation_mode(OperationMode::Standby).map_err(at("switch to standby mode"))?;
        self.write_register(REG_SPI_STATUS, 0xFFFF_FFFF).map_err(at("clear SPI error"))?;
        self.clear_power_on_flag().map_err(at("clear device interrupt flags"))?;

        // Following registers can be changed only while CCCR.INIT = CCCR.CCE = 1
        self.unprotect_config_registers().map_err(at("unprotect config registers"))?;
        self.write_command(&TCAN455xController::set_mcan_cccr()).map_err(at("configure CCCR"))?;
        self.configure_global_filter().map_err(at("configure global filter"))?;
        self.configure_bit_timing().map_err(at("configure bit timing"))?;
        self.clear_mram().map_err(at("clear MRAM"))?;
        self.configure_mram().map_err(at("configure MRAM"))?;
        self.configure_id_filter(sidf, xidf).map_err(at("configure SID/XID filter"))?;
        self.protect_config_registers().map_err(at("protect config registers"))?;

        self.enable_loop_back_if_test_mode().map_err(at("configure test mode"))?;
        self.configure_mcan_interrupt().map_err(at("configure MCAN interrupt"))?;
        self.write_command(&TCAN455xController::set_device_modes_and_pins()).map_err(at("configure mode and pins"))?;
        self.switch_operation_mode(OperationMode::Normal).map_err(at("switch to normal mode"))?;
        self.write_register(REG_MCAN_IR, 0xFFFF_FFFF).map_err(at("clear MCAN interrupt flags"))?;

        Ok(())
    }

    /// Shift into the sleep mode.
    pub fn close(&mut self) -> Result<()> {
        self.switch_operation_mode(OperationMode::Sleep)
    }

    pub fn reset(&mut self) -> Result<()> {
        self.driver.reset().map_err(Error::Bus)
    }

    /// SPI has no acknowledgement, so this is the only way to know whether TCAN455x is really there.
    fn check_device_id(&mut self) -> Result<()> {
        let id: String = self.get_device_id()?;
        if id.starts_with("TCAN") { Ok(()) } else { Err(Error::UnexpectedDevice(id)) }
    }

    fn switch_operation_mode(&mut self, mode: OperationMode) -> Result<()> {
        let config: u32 = self.read_register(REG_DEV_MODES_AND_PINS)? & !REG_BITS_DEVICE_MODE_DEVICEMODE_MASK;
        let mode: u32 = match mode {
            OperationMode::Normal => REG_BITS_DEVICE_MODE_DEVICEMODE_NORMAL,
            OperationMode::Standby => REG_BITS_DEVICE_MODE_DEVICEMODE_STANDBY,
            OperationMode::Sleep => REG_BITS_DEVICE_MODE_DEVICEMODE_SLEEP,
        };
        self.write_register(REG_DEV_MODES_AND_PINS, config | mode)
    }

    fn clear_power_on_flag(&mut self) -> Result<()> {
        let dev_ir: u32 = self.read_device_irq()?;
        if dev_ir & REG_BITS_DEVICE_IR_PWRON != 0 {
            self.write_register(REG_DEV_IR, dev_ir)?;
        }
        Ok(())
    }

    fn unprotect_config_registers(&mut self) -> Result<()> {
        const UNPROTECTED: u32 = REG_BITS_MCAN_CCCR_INIT | REG_BITS_MCAN_CCCR_CCE;

        let cccr: u32 = self.read_register(REG_MCAN_CCCR)?;
        self.write_register(REG_MCAN_CCCR, TCAN455xController::unprotect_register(cccr))?;

        // INIT is synchronized between clock domains, so that it is not always reflected immediately.
        let deadline: Instant = Instant::now() + CONFIG_TIMEOUT;
        while self.read_register(REG_MCAN_CCCR)? & UNPROTECTED != UNPROTECTED {
            if Instant::now() >= deadline {
                return Err(Error::Timeout("MCAN did not enter the initialization mode"));
            }
            thread::sleep(POLLING_INTERVAL);
        }
        Ok(())
    }

    fn protect_config_registers(&mut self) -> Result<()> {
        let cccr: u32 = self.read_register(REG_MCAN_CCCR)?;
        self.write_register(REG_MCAN_CCCR, TCAN455xController::protect_register(cccr))
    }

    /// Accept all frames which do not match any filters into Rx FIFO 1, and reject remote frames.
    fn configure_global_filter(&mut self) -> Result<()> {
        const ANFS: u32 = 1;
        const ANFE: u32 = 1;
        const RRFS: u32 = 0;
        const RRFE: u32 = 0;
        const GFC: u32 = ((ANFS << 4) | (ANFE << 2) | (RRFS << 1) | (RRFE << 0)) & REG_BITS_MCAN_GFC_MASK;
        self.write_register(REG_MCAN_GFC, GFC)
    }

    fn configure_bit_timing(&mut self) -> Result<()> {
        self.write_command(&TCAN455xController::set_dbtp())?;
        self.write_command(&TCAN455xController::set_nbtp())?;
        self.write_command(&TCAN455xController::set_tdcr())?;
        self.write_command(&TCAN455xController::set_tscc())
    }

    fn clear_mram(&mut self) -> Result<()> {
        const WORDS: usize = 64;
        for offset in (0..MRAM_SIZE).step_by(4 * WORDS) {
            self.write_registers(REG_MRAM + offset as u16, &[0; WORDS])?;
        }
        Ok(())
    }

    fn configure_mram(&mut self) -> Result<()> {
        self.write_command(&TCAN455xController::set_sidfc())?;
        self.write_command(&TCAN455xController::set_xidfc())?;
        self.write_command(&TCAN455xController::set_rxf0c())?;
        self.write_command(&TCAN455xController::set_rxf1c())?;
        self.write_command(&TCAN455xController::set_rxbc())?;
        self.write_command(&TCAN455xController::set_rxesc())?;
        self.write_command(&TCAN455xController::set_txefc())?;
        self.write_command(&TCAN455xController::set_txbc())?;
        self.write_command(&TCAN455xController::set_txesc())
    }

    /// Unspecified filters are left disabled, because MRAM has been cleared.
    fn configure_id_filter(&mut self, sidf: &[SIDConfig], xidf: &[XIDConfig]) -> Result<()> {
        if !sidf.is_empty() {
            self.write_command(&TCAN455xController::set_sid(sidf))?;
        }
        if !xidf.is_empty() {
            self.write_command(&TCAN455xController::set_xid(xidf))?;
        }
        Ok(())
    }

    fn configure_mcan_interrupt(&mut self) -> Result<()> {
        self.write_command(&TCAN455xController::set_mcan_ie())?;
        self.write_command(&TCAN455xController::set_mcan_ile())
    }

    /// The test register can be written only when CCCR.TEST = CCCR.MON = 1.
    fn enable_loop_back_if_test_mode(&mut self) -> Result<()> {
        const TEST_MODE: u32 = REG_BITS_MCAN_CCCR_TEST | REG_BITS_MCAN_CCCR_MON;

        if self.read_register(REG_MCAN_CCCR)? & TEST_MODE == TEST_MODE {
            let test: u32 = self.read_register(REG_MCAN_TEST)?;
            self.write_register(REG_MCAN_TEST, test | REG_BITS_MCAN_TEST_LOOP_BACK)?;
        }
        Ok(())
    }
}

/// Transmission and reception
impl<D: TCAN455xDriver> TCAN455xTranceiver<D> {

    /// Put a CAN FD frame with an extended ID on the Tx FIFO.
    ///
    /// If the length of `data` is not a valid length of CAN FD, zeros are padded to the next valid length.
    pub fn transmit(&mut self, xid: u32, data: &[u8]) -> Result<()> {

        if data.len() > MAX_DATA_LENGTH {
            return Err(Error::InvalidArgument("data length of a CAN frame"));
        }
        if xid > ELEMENT_EXT_ID_MASK {
            return Err(Error::InvalidArgument("extended ID"));
        }
        let dlc: u32 = dlen_to_dlc(data.len()).ok_or(Error::InvalidArgument("data length of a CAN frame"))?;

        let put_index: u32 = self.wait_for_tx_fifo()?;

        let mut element: Vec<u32> = vec![
            ELEMENT_XTD | xid,
            ELEMENT_MM | ELEMENT_EFC | ELEMENT_FDF | ELEMENT_BRS | (dlc << ELEMENT_DLC_OFFSET),
        ];
        let mut payload: Vec<u8> = data.to_vec();
        payload.resize(dlc_to_dlen(dlc, true).next_multiple_of(4), 0);
        element.extend(payload.chunks_exact(4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]])));

        self.write_registers(TCAN455xController::get_txdata_start_addr(put_index as u16), &element)?;
        self.write_register(REG_MCAN_TXBAR, 1 << put_index)
    }

    /// Wait for a room in the Tx FIFO, and return the put index.
    fn wait_for_tx_fifo(&mut self) -> Result<u32> {
        let deadline: Instant = Instant::now() + TX_TIMEOUT;
        loop {
            let txfqs: u32 = self.read_register(REG_MCAN_TXFQS)?;
            let free_level: u32 = txfqs & 0x3F;
            if free_level != 0 {
                return Ok((txfqs >> 16) & 0x1F);
            }
            if Instant::now() >= deadline {
                return Err(Error::TxFifoFull);
            }
            thread::sleep(POLLING_INTERVAL);
        }
    }

    /// Read all frames out of the Rx FIFOs. It returns an empty vector when nothing has been received.
    pub fn receive(&mut self) -> Result<Vec<CanFrame>> {

        if !self.rx_pending {
            if self.read_device_irq()? & REG_BITS_DEVICE_IR_M_CAN_INT == 0 {
                return Ok(vec![]);
            }

            // Clear the flags before reading the FIFOs, so that a frame received from now on raises them again.
            let mcan_ir: u32 = self.read_register(REG_MCAN_IR)?;
            self.rx_pending = true;
            self.write_register(REG_MCAN_IR, mcan_ir)?;
        }

        let mut frames: Vec<CanFrame> = self.read_rx_fifo(0)?;
        frames.extend(self.read_rx_fifo(1)?);
        self.rx_pending = false;

        Ok(frames)
    }

    /// The fill level is the only criterion: an interrupt flag may be raised by a frame which has already been read.
    fn read_rx_fifo(&mut self, ch: usize) -> Result<Vec<CanFrame>> {
        const STATUS_ADDR: [u16; 2] = [REG_MCAN_RXF0S, REG_MCAN_RXF1S];
        const ACK_ADDR: [u16; 2] = [REG_MCAN_RXF0A, REG_MCAN_RXF1A];

        let fifo_size: u32 = RXDATA_FIFOSIZE[ch];
        let words_per_element: usize = RXDATA_BLOCKSIZE[ch] as usize / 4;

        let status: u32 = self.read_register(STATUS_ADDR[ch])?;
        let fill_level: u32 = (status & 0x7F).min(fifo_size);
        let get_index: u32 = (status >> 8) & 0x3F;

        if fill_level == 0 {
            return Ok(vec![]);
        }

        // Elements may wrap around the end of the FIFO.
        let len_to_end: u32 = fill_level.min(fifo_size.saturating_sub(get_index));
        let mut elements: Vec<u32> = Vec::with_capacity(fill_level as usize * words_per_element);
        for (index, len) in [(get_index, len_to_end), (0, fill_level - len_to_end)] {
            if len != 0 {
                let addr: u16 = TCAN455xController::get_rxdata_start_addr(ch as u16, index as u16);
                elements.extend(self.read_registers(addr, len as usize * words_per_element)?);
            }
        }

        // Acknowledging the last element releases all of the preceding ones.
        self.write_register(ACK_ADDR[ch], (get_index + fill_level - 1) % fifo_size)?;

        Ok(elements.chunks_exact(words_per_element).map(parse_rx_element).collect())
    }
}

fn parse_rx_element(element: &[u32]) -> CanFrame {
    let extended: bool = element[0] & ELEMENT_XTD != 0;
    let id: u32 = if extended {
        element[0] & ELEMENT_EXT_ID_MASK
    } else {
        (element[0] >> ELEMENT_STD_ID_OFFSET) & ELEMENT_STD_ID_MASK
    };

    let dlen: usize = dlc_to_dlen(element[1] >> ELEMENT_DLC_OFFSET, element[1] & ELEMENT_FDF != 0);
    let data: Vec<u8> = element[2..].iter().flat_map(|x| x.to_le_bytes()).take(dlen).collect();

    CanFrame { id, extended, data }
}
