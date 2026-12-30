use std::{io, thread, time::Duration};

use rppal::gpio::{Gpio, InputPin, OutputPin};
use rppal::spi::{Bus, Error as SpiError, Mode, SlaveSelect, Spi};

use super::TCAN455xDriver;
use crate::{Error, Result};

const TCAN_RESET_PIN_BCM: u8 = 5;
const ADC_RESET_PIN_BCM: u8 = 26;

const TCAN_RESET_WAIT_TIME: Duration = Duration::from_millis(5);
const ADC_RESET_WAIT_TIME: Duration = Duration::from_millis(100);

// Pin assignment which depends on a board
#[cfg(feature="raspberrypi")]
mod board {
    pub const GPIO_INPUT_PIN_NUM: usize = 7;
    pub const GPIO_OUTPUT_PIN_NUM: usize = 1;
    pub const GPIO_INPUT_PIN_BCM: [u8; GPIO_INPUT_PIN_NUM] = [3, 2, 18, 4, 27, 17, 22];
    pub const GPIO_OUTPUT_PIN_BCM: [u8; GPIO_OUTPUT_PIN_NUM] = [23];
}

#[cfg(feature="raspberrypi_cm")]
mod board {
    pub const GPIO_INPUT_PIN_NUM: usize = 10;
    pub const GPIO_OUTPUT_PIN_NUM: usize = 2;
    pub const GPIO_INPUT_PIN_BCM: [u8; GPIO_INPUT_PIN_NUM] = [15, 24, 2, 3, 4, 17, 27, 22, 25, 7];
    pub const GPIO_OUTPUT_PIN_BCM: [u8; GPIO_OUTPUT_PIN_NUM] = [23, 18];
}

pub use board::{GPIO_INPUT_PIN_NUM, GPIO_OUTPUT_PIN_NUM};
use board::{GPIO_INPUT_PIN_BCM, GPIO_OUTPUT_PIN_BCM};

// SPI0 for TCAN455x: BCM 8, 9, 10, 11
const TCAN_SPI_CLK_FREQ: u32 = 18_000_000;
// SPI1 for ADC: BCM 18, 19, 20, 21
const ADC_SPI_CLK_FREQ: u32 = 8_000_000;
// SPI5 for WS2812: BCM 12, 13, 14, 16
const WS2812_SPI_CLK_FREQ: u32 = 5_000_000;

fn to_io_error(err: SpiError) -> io::Error {
    match err {
        SpiError::Io(e) => e,
        e => io::Error::other(e),
    }
}

pub struct RaspiDriver {
    tcan_spi: Spi,
    adc_spi: Spi,
    ws2812_spi: Spi,
    tcan_reset_pin: OutputPin,
    adc_reset_pin: OutputPin,
    input_pins: Vec<InputPin>,
    output_pins: Vec<OutputPin>,
}

impl RaspiDriver {
    pub fn new() -> Result<Self> {
        let open_spi = |bus: Bus, freq: u32| {
            Spi::new(bus, SlaveSelect::Ss0, freq, Mode::Mode0).map_err(|e| Error::Open(to_io_error(e)))
        };

        let gpio: Gpio = Gpio::new().map_err(|e| Error::Open(io::Error::other(e)))?;
        let get_pin = |pin: u8| gpio.get(pin).map_err(|e| Error::Open(io::Error::other(e)));

        Ok(Self {
            tcan_spi: open_spi(Bus::Spi0, TCAN_SPI_CLK_FREQ)?,
            adc_spi: open_spi(Bus::Spi1, ADC_SPI_CLK_FREQ)?,
            ws2812_spi: open_spi(Bus::Spi5, WS2812_SPI_CLK_FREQ)?,
            tcan_reset_pin: get_pin(TCAN_RESET_PIN_BCM)?.into_output(),
            adc_reset_pin: get_pin(ADC_RESET_PIN_BCM)?.into_output(),
            input_pins: GPIO_INPUT_PIN_BCM
                .iter()
                .map(|&pin| Ok(get_pin(pin)?.into_input()))
                .collect::<Result<_>>()?,
            output_pins: GPIO_OUTPUT_PIN_BCM
                .iter()
                .map(|&pin| Ok(get_pin(pin)?.into_output()))
                .collect::<Result<_>>()?,
        })
    }

    /// Set all output pins. The n-th bit of `state` corresponds to the n-th pin.
    pub fn gpo_write(&mut self, state: u8) {
        for (i, pin) in self.output_pins.iter_mut().enumerate() {
            if state & (1 << i) != 0 { pin.set_high() } else { pin.set_low() }
        }
    }

    /// # Panics
    /// Panics if `channel` is not less than `GPIO_INPUT_PIN_NUM`.
    pub fn gpi_read(&self, channel: usize) -> bool {
        self.input_pins[channel].is_high()
    }

    pub fn gpi_read_all(&self) -> [bool; GPIO_INPUT_PIN_NUM] {
        std::array::from_fn(|i| self.input_pins[i].is_high())
    }

    pub fn ws2812_write(&mut self, buffer: &[u8]) -> Result<()> {
        self.ws2812_spi.write(buffer).map_err(|e| Error::Bus(to_io_error(e)))?;
        Ok(())
    }

    pub fn adc_reset(&mut self) {
        self.adc_reset_pin.set_high();
        thread::sleep(ADC_RESET_WAIT_TIME);
        self.adc_reset_pin.set_low();
        thread::sleep(ADC_RESET_WAIT_TIME);
    }

    pub fn adc_read(&mut self) -> Result<[u8; 3]> {
        let mut buffer: [u8; 3] = [0; 3];
        self.adc_spi.read(&mut buffer).map_err(|e| Error::Bus(to_io_error(e)))?;
        Ok(buffer)
    }
}

impl TCAN455xDriver for RaspiDriver {
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        self.tcan_spi.write(data).map_err(to_io_error)?;
        Ok(())
    }

    fn transfer_in_place(&mut self, data: &mut [u8]) -> io::Result<()> {
        let mut rx_buffer: Vec<u8> = vec![0; data.len()];
        self.tcan_spi.transfer(&mut rx_buffer, data).map_err(to_io_error)?;
        data.copy_from_slice(&rx_buffer);
        Ok(())
    }

    fn reset(&mut self) -> io::Result<()> {
        self.tcan_reset_pin.set_high();
        thread::sleep(TCAN_RESET_WAIT_TIME);
        self.tcan_reset_pin.set_low();
        thread::sleep(TCAN_RESET_WAIT_TIME);
        Ok(())
    }
}
