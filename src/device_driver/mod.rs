#[cfg(feature="usb-ftdi")]
pub mod ftdi;

#[cfg(any(feature="raspberrypi", feature="raspberrypi_cm"))]
pub mod raspberrypi;

use std::io;

/// Physical access to TCAN455x.
///
/// Everything above this trait is independent of the hardware between a host and TCAN455x.
/// Errors returned from this trait are always regarded as failures of the interface device.
pub trait TCAN455xDriver {
    /// Send all of `data` while the chip select is asserted.
    fn write(&mut self, data: &[u8]) -> io::Result<()>;
    /// Send all of `data` while the chip select is asserted, and replace it by received data.
    fn transfer_in_place(&mut self, data: &mut [u8]) -> io::Result<()>;
    /// Hardware reset
    fn reset(&mut self) -> io::Result<()>;
}

/// Driver selected by a cargo feature
#[cfg(feature="usb-ftdi")]
pub type DefaultDriver = ftdi::FtdiDriver;

/// Driver selected by a cargo feature
#[cfg(any(feature="raspberrypi", feature="raspberrypi_cm"))]
pub type DefaultDriver = raspberrypi::RaspiDriver;

/// Placeholder when no hardware feature is enabled. It can never be instantiated.
#[cfg(not(any(feature="usb-ftdi", feature="raspberrypi", feature="raspberrypi_cm")))]
pub enum DefaultDriver {}

#[cfg(not(any(feature="usb-ftdi", feature="raspberrypi", feature="raspberrypi_cm")))]
impl TCAN455xDriver for DefaultDriver {
    fn write(&mut self, _data: &[u8]) -> io::Result<()> { match *self {} }
    fn transfer_in_place(&mut self, _data: &mut [u8]) -> io::Result<()> { match *self {} }
    fn reset(&mut self) -> io::Result<()> { match *self {} }
}
