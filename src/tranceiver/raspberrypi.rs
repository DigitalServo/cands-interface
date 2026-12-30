use crate::device_driver::raspberrypi::{RaspiDriver, GPIO_INPUT_PIN_NUM};
use crate::Result;

/// Peripherals on the Raspberry Pi boards
impl super::TCAN455xTranceiver<RaspiDriver> {

    pub fn gpo_write(&mut self, state: u8) {
        self.driver.gpo_write(state)
    }

    pub fn gpi_read(&mut self, channel: usize) -> bool {
        self.driver.gpi_read(channel)
    }

    pub fn gpi_read_all(&mut self) -> [bool; GPIO_INPUT_PIN_NUM] {
        self.driver.gpi_read_all()
    }

    pub fn ws2812_write(&mut self, buffer: &[u8]) -> Result<()> {
        self.driver.ws2812_write(buffer)
    }

    pub fn adc_reset(&mut self) -> Result<()> {
        self.driver.adc_reset();
        Ok(())
    }

    pub fn adc_read(&mut self) -> Result<[u8; 3]> {
        self.driver.adc_read()
    }
}
