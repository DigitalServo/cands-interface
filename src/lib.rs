#[cfg(all(feature="usb-ftdi", any(feature="raspberrypi", feature="raspberrypi_cm")))]
compile_error!("Features \"usb-ftdi\" and \"raspberrypi\"/\"raspberrypi_cm\" are mutually exclusive.");

#[cfg(all(feature="raspberrypi", feature="raspberrypi_cm"))]
compile_error!("Features \"raspberrypi\" and \"raspberrypi_cm\" are mutually exclusive.");

mod device_driver;
mod error;
mod frame;
mod tcan4550;
mod tranceiver;

#[cfg(any(test, feature="simulator"))]
pub mod simulator;

pub use device_driver::{DefaultDriver, TCAN455xDriver};
pub use error::{Error, Result};
pub use frame::{CanFrame, MAX_DATA_LENGTH};
pub use tcan4550::id_filter::{SIDConfig, XIDConfig};
pub use tcan4550::register as tcan4550_register;
pub use tranceiver::TCAN455xTranceiver;

#[cfg(any(feature="raspberrypi", feature="raspberrypi_cm"))]
pub use device_driver::raspberrypi::{GPIO_INPUT_PIN_NUM, GPIO_OUTPUT_PIN_NUM};
