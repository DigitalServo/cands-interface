//! Register-level simulator of TCAN4550 for tests without hardware.

use std::{collections::{BTreeMap, VecDeque}, io, sync::{Arc, Mutex, MutexGuard}};

use crate::frame::{dlc_to_dlen, dlen_to_dlc};
use crate::tcan4550::{controller::{configurator::mram::*, TCAN455xController}, register::*};
use crate::{CanFrame, TCAN455xDriver};

const FIFO1_SIZE: u32 = RXDATA_FIFOSIZE[1];
const TX_FIFO_SIZE: u32 = MRAMCONFIG_NUMOFELEMENTS_TXBC;

type Responder = Box<dyn FnMut(&CanFrame) -> Vec<CanFrame> + Send>;

#[derive(Default)]
struct State {
    registers: BTreeMap<u16, u32>,
    writes: Vec<(u16, Vec<u32>)>,
    transmitted: Vec<CanFrame>,
    rx_queue: VecDeque<CanFrame>,
    rx_get_index: u32,
    rx_fill_level: u32,
    tx_put_index: u32,
    tx_fill_level: u32,
    is_bus_open: bool,
    is_unplugged: bool,
    transfers_until_unplugged: Option<usize>,
    responder: Option<Responder>,
}

/// Simulated TCAN4550. Clones share the same state, so that a test can keep a handle.
#[derive(Clone, Default)]
pub struct Simulator {
    state: Arc<Mutex<State>>,
}

impl Simulator {
    pub fn new() -> Self {
        let simulator: Self = Self::default();
        simulator.lock().power_on();
        simulator
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Put a frame on the bus. It is stored in the Rx FIFO 1.
    /// When the FIFO is full, the frame waits for a room instead of overwriting the oldest one.
    pub fn receive_from_bus(&self, frame: CanFrame) {
        let mut state = self.lock();
        state.rx_queue.push_back(frame);
        state.fill_rx_fifo();
    }

    /// Set a behavior of other nodes: frames returned from `responder` are received after each transmission.
    pub fn set_responder(&self, responder: impl FnMut(&CanFrame) -> Vec<CanFrame> + Send + 'static) {
        self.lock().responder = Some(Box::new(responder));
    }

    /// Without other nodes on the bus, frames stay in the Tx FIFO.
    pub fn set_bus_open(&self, is_bus_open: bool) {
        self.lock().is_bus_open = is_bus_open;
    }

    /// All SPI transfers fail after this call.
    pub fn unplug(&self) {
        self.lock().is_unplugged = true;
    }

    /// SPI transfers fail after `transfers` successes, until `replug` is called.
    pub fn unplug_after(&self, transfers: usize) {
        self.lock().transfers_until_unplugged = Some(transfers);
    }

    pub fn replug(&self) {
        let mut state = self.lock();
        state.is_unplugged = false;
        state.transfers_until_unplugged = None;
    }

    pub fn set_register(&self, addr: u16, value: u32) {
        self.lock().registers.insert(addr, value);
    }

    pub fn register(&self, addr: u16) -> u32 {
        self.lock().read(addr)
    }

    /// Frames sent to the bus
    pub fn transmitted(&self) -> Vec<CanFrame> {
        self.lock().transmitted.clone()
    }

    /// History of write commands: (address, data)
    pub fn writes(&self) -> Vec<(u16, Vec<u32>)> {
        self.lock().writes.clone()
    }
}

impl State {
    fn power_on(&mut self) {
        self.registers.clear();
        self.registers.insert(REG_SPI_DEVICE_ID0, u32::from_le_bytes(*b"TCAN"));
        self.registers.insert(REG_SPI_DEVICE_ID1, u32::from_le_bytes(*b"4550"));
        self.registers.insert(REG_DEV_IR, REG_BITS_DEVICE_IR_PWRON);
        self.registers.insert(REG_DEV_MODES_AND_PINS, 0xC800_0468);
        self.registers.insert(REG_MCAN_CCCR, 0x0000_0019);
        (self.rx_get_index, self.rx_fill_level) = (0, 0);
        (self.tx_put_index, self.tx_fill_level) = (0, 0);
    }

    fn check_connection(&mut self) -> io::Result<()> {
        if let Some(n) = &mut self.transfers_until_unplugged {
            if *n == 0 { self.is_unplugged = true } else { *n -= 1 }
        }
        if self.is_unplugged { Err(io::Error::other("simulated device is unplugged")) } else { Ok(()) }
    }

    fn get(&self, addr: u16) -> u32 {
        self.registers.get(&addr).copied().unwrap_or(0)
    }

    fn read(&self, addr: u16) -> u32 {
        match addr {
            REG_DEV_IR => {
                let mcan_int: bool = self.get(REG_MCAN_IR) & self.get(REG_MCAN_IE) != 0;
                self.get(REG_DEV_IR) | if mcan_int { REG_BITS_DEVICE_IR_M_CAN_INT } else { 0 }
            },
            REG_MCAN_RXF1S => {
                let put_index: u32 = (self.rx_get_index + self.rx_fill_level) % FIFO1_SIZE;
                (put_index << 16) | (self.rx_get_index << 8) | self.rx_fill_level
            },
            REG_MCAN_TXFQS => (self.tx_put_index << 16) | (TX_FIFO_SIZE - self.tx_fill_level),
            _ => self.get(addr),
        }
    }

    fn write(&mut self, addr: u16, data: u32) {
        match addr {
            REG_DEV_IR | REG_MCAN_IR | REG_SPI_STATUS => { *self.registers.entry(addr).or_insert(0) &= !data; },
            REG_MCAN_RXF1A => {
                let released: u32 = (data + FIFO1_SIZE - self.rx_get_index) % FIFO1_SIZE + 1;
                self.rx_get_index = (data + 1) % FIFO1_SIZE;
                self.rx_fill_level = self.rx_fill_level.saturating_sub(released);
                self.fill_rx_fifo();
            },
            REG_MCAN_TXBAR => {
                self.tx_put_index = (self.tx_put_index + 1) % TX_FIFO_SIZE;
                if self.is_bus_open {
                    self.tx_fill_level += 1;
                } else {
                    self.transmit(data.trailing_zeros());
                }
            },
            _ => { self.registers.insert(addr, data); },
        }
    }

    fn transmit(&mut self, index: u32) {
        let addr: u16 = TCAN455xController::get_txdata_start_addr(index as u16);
        let dlen: usize = dlc_to_dlen(self.get(addr + 4) >> 16, true);
        let data: Vec<u8> = (0..16).flat_map(|i| self.get(addr + 8 + 4 * i).to_le_bytes()).take(dlen).collect();
        let frame: CanFrame = CanFrame { id: self.get(addr) & 0x1FFF_FFFF, extended: true, data };

        if let Some(mut responder) = self.responder.take() {
            self.rx_queue.extend(responder(&frame));
            self.responder = Some(responder);
        }
        self.transmitted.push(frame);
        self.fill_rx_fifo();
    }

    fn fill_rx_fifo(&mut self) {
        while self.rx_fill_level < FIFO1_SIZE {
            let Some(frame) = self.rx_queue.pop_front() else { return };

            let put_index: u32 = (self.rx_get_index + self.rx_fill_level) % FIFO1_SIZE;
            let addr: u16 = TCAN455xController::get_rxdata_start_addr(1, put_index as u16);
            let id: u32 = if frame.extended { (1 << 30) | frame.id } else { frame.id << 18 };
            let dlc: u32 = dlen_to_dlc(frame.data.len()).expect("data length of a CAN frame");
            let mut data: Vec<u8> = frame.data;
            data.resize(64, 0);

            self.registers.insert(addr, id);
            self.registers.insert(addr + 4, (1 << 21) | (dlc << 16));
            for (i, x) in data.chunks_exact(4).enumerate() {
                self.registers.insert(addr + 8 + 4 * i as u16, u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
            }
            self.rx_fill_level += 1;
            *self.registers.entry(REG_MCAN_IR).or_insert(0) |= REG_BITS_MCAN_IR_RF1N;
        }
    }
}

impl TCAN455xDriver for Simulator {
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        let mut state = self.lock();
        state.check_connection()?;

        let addr: u16 = u16::from_be_bytes([data[1], data[2]]);
        let words: Vec<u32> = data[4..].chunks_exact(4).map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]])).collect();
        assert_eq!((data[0], data[3] as usize), (0x61, words.len()), "malformed write command");

        state.writes.push((addr, words.clone()));
        for (i, word) in words.into_iter().enumerate() {
            state.write(addr + 4 * i as u16, word);
        }
        Ok(())
    }

    fn transfer_in_place(&mut self, data: &mut [u8]) -> io::Result<()> {
        let mut state = self.lock();
        state.check_connection()?;

        let addr: u16 = u16::from_be_bytes([data[1], data[2]]);
        assert_eq!((data[0], data[3] as usize), (0x41, data.len() / 4 - 1), "malformed read command");

        for (i, x) in data[4..].chunks_exact_mut(4).enumerate() {
            x.copy_from_slice(&state.read(addr + 4 * i as u16).to_be_bytes());
        }
        Ok(())
    }

    fn reset(&mut self) -> io::Result<()> {
        let mut state = self.lock();
        state.check_connection()?;
        state.power_on();
        Ok(())
    }
}
