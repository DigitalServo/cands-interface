use std::{io, thread, time::Duration};

use ftdi_embedded_hal::{
    eh1::{digital::OutputPin as _, spi::SpiDevice as _},
    libftd2xx::{Ft232h, Ftdi},
    Error as FtdiError, FtHal, OutputPin, SpiDevice,
};

use super::TCAN455xDriver;
use crate::{Error, Result};

const SPI_CLK_FREQ: u32 = 15_000_000;
const TCAN455X_CS_INDEX: u8 = 3;
const RESET_WAIT_TIME: Duration = Duration::from_millis(5);

fn to_io_error<E>(err: FtdiError<E>) -> io::Error
where
    E: std::error::Error + Send + Sync + 'static
{
    match err {
        FtdiError::Io(e) => e,
        FtdiError::Backend(e) => io::Error::other(e),
        FtdiError::Hal(e) => io::Error::other(format!("FTDI HAL error: {e:?}")),
    }
}

/// FT232H: SPI on AD0-AD3, reset on AD4
pub struct FtdiDriver {
    // SPI mode 0 (default of SpiDevice)
    spi: SpiDevice<Ft232h>,
    reset_pin: OutputPin<Ft232h>,
    // AD5-AD7 are not used, but kept low.
    unused_pins: [OutputPin<Ft232h>; 3],
}

impl FtdiDriver {
    pub fn new() -> Result<Self> {
        let device: Ftdi = Ftdi::new().map_err(|e| Error::Open(io::Error::other(e)))?;
        let device: Ft232h = device.try_into().map_err(|e| Error::Open(io::Error::other(e)))?;

        Self::from_device(device).map_err(Error::Open)
    }

    fn from_device(device: Ft232h) -> io::Result<Self> {
        let hal: FtHal<Ft232h> = FtHal::init_freq(device, SPI_CLK_FREQ).map_err(to_io_error)?;

        Ok(Self {
            spi: hal.spi_device(TCAN455X_CS_INDEX).map_err(to_io_error)?,
            reset_pin: hal.ad4().map_err(to_io_error)?,
            unused_pins: [
                hal.ad5().map_err(to_io_error)?,
                hal.ad6().map_err(to_io_error)?,
                hal.ad7().map_err(to_io_error)?,
            ],
        })
    }
}

impl TCAN455xDriver for FtdiDriver {
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        self.spi.write(data).map_err(to_io_error)
    }

    fn transfer_in_place(&mut self, data: &mut [u8]) -> io::Result<()> {
        self.spi.transfer_in_place(data).map_err(to_io_error)
    }

    fn reset(&mut self) -> io::Result<()> {
        for pin in &mut self.unused_pins {
            pin.set_low().map_err(to_io_error)?;
        }

        self.reset_pin.set_high().map_err(to_io_error)?;
        thread::sleep(RESET_WAIT_TIME);
        self.reset_pin.set_low().map_err(to_io_error)?;
        thread::sleep(RESET_WAIT_TIME);

        // Operating an OutputPin of ftdi-embedded-hal also drives the chip select low, and it is kept low.
        // TCAN455x needs its falling edge after the reset, otherwise it ignores the first access.
        // An empty transaction returns the chip select to high.
        self.spi.transaction(&mut []).map_err(to_io_error)
    }
}
