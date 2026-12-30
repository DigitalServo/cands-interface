use super::*;
use crate::simulator::Simulator;

const SIDF: [SIDConfig; 2] = [
    SIDConfig { sft: 3, sfec: 0, sidf1: 0x123, sidf2: 0x456 },
    SIDConfig { sft: 3, sfec: 5, sidf1: 0x123, sidf2: 0x456 },
];
const XIDF: [XIDConfig; 1] = [XIDConfig { eft: 0, efec: 0, eidf1: 0x55555, eidf2: 0x77777 }];

fn setup() -> (Simulator, TCAN455xTranceiver<Simulator>) {
    let simulator = Simulator::new();
    let mut tranceiver = TCAN455xTranceiver::with_driver(simulator.clone());
    tranceiver.setup(&SIDF, &XIDF).unwrap();
    (simulator, tranceiver)
}

fn frame(id: u32, len: usize) -> CanFrame {
    CanFrame { id, extended: true, data: (0..len).map(|x| x as u8 ^ id as u8).collect() }
}

#[test]
fn setup_enters_normal_mode() {
    let (simulator, mut tranceiver) = setup();
    let mode = simulator.register(REG_DEV_MODES_AND_PINS) & REG_BITS_DEVICE_MODE_DEVICEMODE_MASK;
    assert_eq!(mode, REG_BITS_DEVICE_MODE_DEVICEMODE_NORMAL);
    assert_eq!(simulator.register(REG_MCAN_CCCR), REG_BITS_MCAN_CCCR_BRSE | REG_BITS_MCAN_CCCR_FDOE);
    // 500 kbps: NSJW = 8, NBRP = 2, NTSEG1 = 31, NTSEG2 = 8 (each field is value - 1)
    assert_eq!(simulator.register(REG_MCAN_NBTP), (7 << 25) | (1 << 16) | (30 << 8) | 7);
    assert_eq!(tranceiver.get_device_id().unwrap(), "TCAN4550");
}

#[test]
fn setup_reports_error_instead_of_panic() {
    // Whenever the device is unplugged, an error is returned.
    for transfers in 0.. {
        let simulator = Simulator::new();
        let mut tranceiver = TCAN455xTranceiver::with_driver(simulator.clone());
        simulator.unplug_after(transfers);
        match tranceiver.setup(&SIDF, &XIDF) {
            Ok(()) => { assert!(transfers > 30); break; },
            Err(err) => assert!(matches!(err, Error::Setup { .. }) && err.is_disconnected(), "{err}"),
        }
    }
}

#[test]
fn setup_detects_missing_chip() {
    struct Floating;
    impl TCAN455xDriver for Floating {
        fn write(&mut self, _: &[u8]) -> std::io::Result<()> { Ok(()) }
        fn transfer_in_place(&mut self, data: &mut [u8]) -> std::io::Result<()> { data.fill(0xFF); Ok(()) }
        fn reset(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    let err = TCAN455xTranceiver::with_driver(Floating).setup(&SIDF, &XIDF).unwrap_err();
    assert!(!err.is_disconnected());
    let Error::Setup { source, .. } = err else { panic!() };
    assert!(matches!(*source, Error::UnexpectedDevice(_)));
}

#[test]
fn transmit_pads_to_valid_length() {
    let (simulator, mut tranceiver) = setup();
    for (len, expected) in [(0, 0), (1, 1), (7, 7), (8, 8), (9, 12), (33, 48), (64, 64)] {
        let sent = frame(0x1234567, len);
        tranceiver.transmit(sent.id, &sent.data).unwrap();
        let received = simulator.transmitted().pop().unwrap();
        assert_eq!(received.id, sent.id);
        assert_eq!(received.data.len(), expected);
        assert_eq!(received.data[..len], sent.data);
        assert!(received.data[len..].iter().all(|&x| x == 0));
    }
    assert!(matches!(tranceiver.transmit(1, &[0; 65]), Err(Error::InvalidArgument(_))));
}

#[test]
fn transmit_fails_when_bus_is_open() {
    let (simulator, mut tranceiver) = setup();
    simulator.set_bus_open(true);
    for _ in 0..MRAMCONFIG_NUMOFELEMENTS_TXBC {
        tranceiver.transmit(1, &[0]).unwrap();
    }
    assert!(matches!(tranceiver.transmit(1, &[0]), Err(Error::TxFifoFull)));
}

#[test]
fn receive_keeps_order_at_any_fill_level() {
    let (simulator, mut tranceiver) = setup();
    let mut id = 0;
    // All combinations of the get index and the fill level appear, including wrap-around and a full FIFO.
    for count in [1, 2, 3, 4, 5, 1, 5, 2, 5, 3, 5, 4, 5, 5, 4, 4, 4, 4, 4, 3, 3, 3, 3, 3] {
        let expected: Vec<CanFrame> = (0..count).map(|_| { id += 1; frame(id, 64) }).collect();
        for frame in &expected { simulator.receive_from_bus(frame.clone()); }
        assert_eq!(tranceiver.receive().unwrap(), expected);
        assert_eq!(tranceiver.receive().unwrap(), vec![]);
    }
}

#[test]
fn receive_does_not_repeat_old_frames_on_spurious_flag() {
    let (simulator, mut tranceiver) = setup();
    for id in 0..3 { simulator.receive_from_bus(frame(id, 8)); }
    assert_eq!(tranceiver.receive().unwrap().len(), 3);

    // The flag was raised by a frame which has already been read out.
    simulator.set_register(REG_MCAN_IR, REG_BITS_MCAN_IR_RF1N);
    assert_eq!(tranceiver.receive().unwrap(), vec![]);
}

#[test]
fn receive_does_not_lose_frames_on_device_error() {
    // Fail at each transfer in receive(): IRQ, IR, clear IR, RXF0S, RXF1S, data
    for transfers in 0..6 {
        let (simulator, mut tranceiver) = setup();
        let expected = vec![frame(1, 8), frame(2, 8)];
        for frame in &expected { simulator.receive_from_bus(frame.clone()); }

        simulator.unplug_after(transfers);
        assert!(tranceiver.receive().unwrap_err().is_disconnected());
        simulator.replug();
        assert_eq!(tranceiver.receive().unwrap(), expected, "failed at {transfers}");
    }
}

#[test]
fn receive_standard_frame() {
    let (simulator, mut tranceiver) = setup();
    let expected = CanFrame { id: 0x123, extended: false, data: vec![] };
    simulator.receive_from_bus(expected.clone());
    assert_eq!(tranceiver.receive().unwrap(), vec![expected]);
}
