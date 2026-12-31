//! Bluetooth LE link. Runs its own single-thread tokio runtime (ADR 0004) and
//! talks to the worker through channels, so nothing async leaks out.
//!
//! Directions (AGENTS.md): firmware `TX` (`…0002`) notifies pad → host,
//! firmware `RX` (`…0003`) is written host → pad. The legacy Nordic UART
//! fallback is the opposite pair.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use btleplug::api::{
    Central, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType,
};
use btleplug::platform::{Manager, Peripheral};
use crossbeam_channel::{Receiver, Sender, unbounded};
use futures::StreamExt;
use uuid::{Uuid, uuid};

use super::framing::encode_line;

pub const SERVICE: Uuid = uuid!("6f63746f-7061-4430-8001-000000000001");
pub const TX: Uuid = uuid!("6f63746f-7061-4430-8001-000000000002");
pub const RX: Uuid = uuid!("6f63746f-7061-4430-8001-000000000003");
pub const LEGACY_SERVICE: Uuid = uuid!("6e400001-b5a3-f393-e0a9-e50e24dcca9e");
pub const LEGACY_WRITE: Uuid = uuid!("6e400002-b5a3-f393-e0a9-e50e24dcca9e");
pub const LEGACY_NOTIFY: Uuid = uuid!("6e400003-b5a3-f393-e0a9-e50e24dcca9e");

pub const DEFAULT_NAME: &str = "OctoPad";
const SCAN_TIME: Duration = Duration::from_secs(10);
const RECONNECT_START: Duration = Duration::from_secs(3);
const RECONNECT_MAX: Duration = Duration::from_secs(60);

/// True for an advertisement of the pad: its service UUID, or (adapters that
/// hide UUIDs) the default name.
pub fn is_pad(service_uuids: &[Uuid], name: Option<&str>) -> bool {
    service_uuids
        .iter()
        .any(|uuid| *uuid == SERVICE || *uuid == LEGACY_SERVICE)
        || name.is_some_and(|n| n.trim().eq_ignore_ascii_case(DEFAULT_NAME))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chars {
    pub notify: Uuid,
    pub write: Uuid,
}

/// Choose the characteristic pair from what the pad exposes.
pub fn pick_chars(found: &[(Uuid, CharPropFlags)]) -> Option<Chars> {
    let has = |uuid: Uuid, flag: CharPropFlags| {
        found.iter().any(|(u, p)| *u == uuid && p.intersects(flag))
    };
    let write_flags = CharPropFlags::WRITE | CharPropFlags::WRITE_WITHOUT_RESPONSE;
    if has(TX, CharPropFlags::NOTIFY | CharPropFlags::READ) && has(RX, write_flags) {
        return Some(Chars {
            notify: TX,
            write: RX,
        });
    }
    if has(LEGACY_NOTIFY, CharPropFlags::NOTIFY) && has(LEGACY_WRITE, write_flags) {
        return Some(Chars {
            notify: LEGACY_NOTIFY,
            write: LEGACY_WRITE,
        });
    }
    None
}

/// One `TX` notification is one complete reply: the firmware answers USB with
/// `Serial.println` but BLE with `bleSend`, which adds no newline. A peer that
/// does delimit lines with `\n` (or sends several at once) is split too.
pub fn notification_lines(bytes: &[u8]) -> Vec<String> {
    // Trailing `\x00` bytes from a GATT read are not part of the line.
    let clean: Vec<u8> = bytes.iter().copied().filter(|byte| *byte != 0).collect();
    String::from_utf8_lossy(&clean)
        .split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BleEvent {
    Connected {
        name: String,
        address: String,
    },
    Disconnected {
        reason: String,
    },
    /// Output the pad cached before we connected (the `TX` read). Display only:
    /// a stale press must never run.
    Backlog(String),
    /// A line the BLE thread wrote on its own (the initial `TIMING` and `INFO`).
    Sent(String),
    Line(String),
}

/// One firmware upload over the OTA characteristics.
pub struct OtaRequest {
    pub version: String,
    pub size: u64,
    pub sha256: String,
    pub key_id: String,
    pub signature: Vec<u8>,
    pub path: std::path::PathBuf,
    pub progress: Box<dyn FnMut(u64, u64) + Send>,
    pub cancel: Arc<std::sync::atomic::AtomicBool>,
    /// Receives exactly one answer.
    pub done: std::sync::mpsc::Sender<Result<(), crate::update::ota::OtaError>>,
}

impl OtaRequest {
    fn refuse(self, reason: &str) {
        let _ = self
            .done
            .send(Err(crate::update::ota::OtaError::Failed(reason.into())));
    }
}

enum BleCommand {
    Ota(Box<OtaRequest>),
    Write(String),
    Release,
    Reconnect,
    Stop,
}

/// A clone of the command channel that can only start uploads, for the update
/// thread. Sends nothing once the session is gone.
#[derive(Clone)]
pub struct OtaSender(tokio::sync::mpsc::UnboundedSender<BleCommand>);

impl OtaSender {
    /// False when the Bluetooth thread has stopped.
    pub fn start(&self, request: OtaRequest) -> bool {
        self.0.send(BleCommand::Ota(Box::new(request))).is_ok()
    }
}

/// A stand-in for the Bluetooth thread: reports 50 % and 100 % progress, then
/// answers every upload with `answer`.
#[cfg(test)]
pub(crate) fn fake_ota_sender(answer: Result<(), crate::update::ota::OtaError>) -> OtaSender {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || {
        while let Some(BleCommand::Ota(mut request)) = rx.blocking_recv() {
            (request.progress)(request.size / 2, request.size);
            (request.progress)(request.size, request.size);
            let _ = request.done.send(answer.clone());
        }
    });
    OtaSender(tx)
}

/// Handle owned by the worker thread.
pub struct BleHandle {
    commands: tokio::sync::mpsc::UnboundedSender<BleCommand>,
    events: Receiver<BleEvent>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl BleHandle {
    /// `initial` is read on every (re)connect and written to the pad: the
    /// `TIMING:` line first, then `INFO`.
    pub fn spawn(
        initial: Arc<Mutex<Vec<String>>>,
        pad_id_file: std::path::PathBuf,
        ble_addr_file: std::path::PathBuf,
    ) -> std::io::Result<Self> {
        let (event_tx, events) = unbounded();
        let (commands, command_rx) = tokio::sync::mpsc::unbounded_channel();
        let thread = std::thread::Builder::new()
            .name("octopad-ble".into())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                runtime.block_on(run(
                    event_tx,
                    command_rx,
                    initial,
                    pad_id_file,
                    ble_addr_file,
                ));
            })?;
        Ok(Self {
            commands,
            events,
            thread: Some(thread),
        })
    }

    pub fn try_event(&self) -> Option<BleEvent> {
        self.events.try_recv().ok()
    }

    pub fn write_line(&self, line: &str) -> bool {
        encode_line(line).is_some()
            && self
                .commands
                .send(BleCommand::Write(line.trim().into()))
                .is_ok()
    }

    pub fn ota_sender(&self) -> OtaSender {
        OtaSender(self.commands.clone())
    }

    pub fn release(&self) {
        let _ = self.commands.send(BleCommand::Release);
    }

    pub fn reconnect(&self) {
        let _ = self.commands.send(BleCommand::Reconnect);
    }
}

impl Drop for BleHandle {
    fn drop(&mut self) {
        let _ = self.commands.send(BleCommand::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

type CommandRx = tokio::sync::mpsc::UnboundedReceiver<BleCommand>;

async fn run(
    events: Sender<BleEvent>,
    mut commands: CommandRx,
    initial: Arc<Mutex<Vec<String>>>,
    pad_id_file: std::path::PathBuf,
    ble_addr_file: std::path::PathBuf,
) {
    let mut delay = RECONNECT_START;
    let mut released = false;
    let mut manager: Option<Manager> = None;
    loop {
        if released {
            match commands.recv().await {
                Some(BleCommand::Reconnect) => released = false,
                Some(BleCommand::Stop) | None => return,
                Some(BleCommand::Ota(request)) => request.refuse("Bluetooth is released"),
                Some(_) => {}
            }
            continue;
        }
        match session(
            &mut manager,
            &events,
            &mut commands,
            &initial,
            &pad_id_file,
            &ble_addr_file,
        )
        .await
        {
            Ok(End::Stop) => return,
            Ok(End::Release) => released = true,
            Ok(End::Dropped) => {
                delay = RECONNECT_START;
                let _ = events.send(BleEvent::Disconnected {
                    reason: "pad disconnected".into(),
                });
            }
            Err(reason) => {
                let _ = events.send(BleEvent::Disconnected { reason });
            }
        }
        if released {
            continue;
        }
        let sleep = tokio::time::sleep(delay);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                () = &mut sleep => break,
                cmd = commands.recv() => match cmd {
                    Some(BleCommand::Stop) | None => return,
                    Some(BleCommand::Release) => { released = true; break; }
                    Some(BleCommand::Reconnect) => break,
                    Some(BleCommand::Write(_)) => {}
                    Some(BleCommand::Ota(request)) => {
                        request.refuse("the pad is not connected over Bluetooth");
                    }
                },
            }
        }
        delay = (delay * 2).min(RECONNECT_MAX);
    }
}

enum End {
    Stop,
    Release,
    Dropped,
}

async fn session(
    manager: &mut Option<Manager>,
    events: &Sender<BleEvent>,
    commands: &mut CommandRx,
    initial: &Arc<Mutex<Vec<String>>>,
    pad_id_file: &std::path::Path,
    ble_addr_file: &std::path::Path,
) -> Result<End, String> {
    if manager.is_none() {
        *manager = Some(
            Manager::new()
                .await
                .map_err(|e| format!("bluetooth: {e}"))?,
        );
    }
    let adapters = match manager.as_ref().unwrap().adapters().await {
        Ok(list) => list,
        Err(e) => {
            *manager = None;
            return Err(format!("bluetooth: {e}"));
        }
    };
    let adapter = adapters.into_iter().next().ok_or("no Bluetooth adapter")?;

    // Scanning and the connect/discover dance can take a while; a stop or a
    // release must not wait for them.
    let setup = async {
        let (peripheral, name) = find_pad(&adapter, pad_id_file, ble_addr_file).await?;
        // The link can drop while Windows reads the GATT table; btleplug then
        // keeps services with no characteristics and never refills them. Start over.
        let mut picked = None;
        let mut all = std::collections::BTreeSet::new();
        let mut last_error = String::from("connect: not connected");
        let mut connect_failures = 0u8;
        for attempt in 0..6 {
            if attempt > 0 {
                let _ = peripheral.disconnect().await;
                tokio::time::sleep(Duration::from_millis(700)).await;
            }
            if let Err(e) = peripheral.connect().await {
                last_error = format!("connect: {e}");
                connect_failures += 1;
                if connect_failures >= 2 {
                    break;
                }
                continue;
            }
            connect_failures = 0;
            if let Err(e) = peripheral.discover_services().await {
                last_error = format!("services: {e}");
                continue;
            }
            all = peripheral.characteristics();
            let found: Vec<_> = all.iter().map(|c| (c.uuid, c.properties)).collect();
            picked = pick_chars(&found);
            if picked.is_some() {
                break;
            }
            last_error = format!("BLE service missing ({} characteristics)", all.len());
        }
        let chars = picked.ok_or(last_error)?;
        Ok::<_, String>((peripheral, name, chars, all))
    };
    let (peripheral, name, chars, all) = tokio::select! {
        ready = setup => ready?,
        end = wait_interrupt(commands) => return Ok(end),
    };
    let notify_char = by_uuid(&all, chars.notify).ok_or("BLE service missing")?;
    let write_char = by_uuid(&all, chars.write).ok_or("BLE service missing")?;

    // Output cached on the pad from before we connected.
    if notify_char.properties.contains(CharPropFlags::READ)
        && let Ok(raw) = peripheral.read(&notify_char).await
    {
        for line in notification_lines(&raw) {
            let _ = events.send(BleEvent::Backlog(line));
        }
    }

    let mut stream = peripheral
        .notifications()
        .await
        .map_err(|e| format!("notify: {e}"))?;
    peripheral
        .subscribe(&notify_char)
        .await
        .map_err(|e| format!("subscribe: {e}"))?;

    let address = peripheral.address().to_string();
    save_ble_address(ble_addr_file, &address);
    let _ = events.send(BleEvent::Connected { name, address });

    let lines = initial.lock().map(|l| l.clone()).unwrap_or_default();
    for line in lines {
        write(&peripheral, &write_char, &line).await;
        let _ = events.send(BleEvent::Sent(line));
    }

    // The notification stream does not always end when the pad goes away.
    let mut watchdog = tokio::time::interval(Duration::from_secs(1));
    let end = loop {
        tokio::select! {
            _ = watchdog.tick() => {
                if !peripheral.is_connected().await.unwrap_or(false) {
                    break End::Dropped;
                }
            }
            note = stream.next() => match note {
                Some(note) if note.uuid == chars.notify => {
                    for line in notification_lines(&note.value) {
                        let _ = events.send(BleEvent::Line(line));
                    }
                }
                Some(_) => {}
                None => break End::Dropped,
            },
            cmd = commands.recv() => match cmd {
                Some(BleCommand::Write(line)) => write(&peripheral, &write_char, &line).await,
                Some(BleCommand::Ota(request)) => {
                    run_ota(&peripheral, &all, *request).await;
                }
                Some(BleCommand::Release) => break End::Release,
                Some(BleCommand::Stop) | None => break End::Stop,
                Some(BleCommand::Reconnect) => {}
            },
        }
    };
    let _ = peripheral.disconnect().await;
    Ok(end)
}

/// Run one upload on the live connection; answers `request.done` exactly once.
async fn run_ota(
    peripheral: &Peripheral,
    all: &std::collections::BTreeSet<Characteristic>,
    request: OtaRequest,
) {
    use crate::update::ota::{self, OTA_CTRL_UUID, OTA_DATA_UUID};
    let find = |text: &str| {
        Uuid::parse_str(text)
            .ok()
            .and_then(|uuid| by_uuid(all, uuid))
    };
    let (Some(control), Some(data)) = (find(OTA_CTRL_UUID), find(OTA_DATA_UUID)) else {
        return request.refuse("this pad's firmware has no wireless update service");
    };
    let mut pad = BleOta {
        peripheral,
        control,
        data,
    };
    let OtaRequest {
        version,
        size,
        sha256,
        key_id,
        signature,
        path,
        mut progress,
        cancel,
        done,
    } = request;
    let result = ota::upload(
        &mut pad,
        &version,
        size,
        &sha256,
        &key_id,
        &signature,
        &path,
        &mut *progress,
        &cancel,
    )
    .await;
    let _ = done.send(result);
}

struct BleOta<'a> {
    peripheral: &'a Peripheral,
    control: Characteristic,
    data: Characteristic,
}

impl crate::update::ota::OtaLink for BleOta<'_> {
    async fn write_control(&mut self, text: &str) -> Result<(), String> {
        self.peripheral
            .write(&self.control, text.as_bytes(), WriteType::WithResponse)
            .await
            .map_err(|e| {
                let word = text.split(' ').next().unwrap_or_default();
                format!("{word} ({} bytes): {e}", text.len())
            })
    }

    async fn read_control(&mut self) -> Result<String, String> {
        let bytes = self
            .peripheral
            .read(&self.control)
            .await
            .map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&bytes).trim().to_string())
    }

    async fn write_data(&mut self, bytes: &[u8]) -> Result<(), String> {
        let kind = if self
            .data
            .properties
            .contains(CharPropFlags::WRITE_WITHOUT_RESPONSE)
        {
            WriteType::WithoutResponse
        } else {
            WriteType::WithResponse
        };
        self.peripheral
            .write(&self.data, bytes, kind)
            .await
            .map_err(|e| format!("data ({} bytes, {kind:?}): {e}", bytes.len()))
    }

    async fn sleep(&mut self, time: Duration) {
        tokio::time::sleep(time).await;
    }
}

fn by_uuid(all: &std::collections::BTreeSet<Characteristic>, uuid: Uuid) -> Option<Characteristic> {
    all.iter().find(|c| c.uuid == uuid).cloned()
}

async fn write(peripheral: &Peripheral, characteristic: &Characteristic, line: &str) {
    let Some(bytes) = encode_line(line) else {
        return;
    };
    let kind = if characteristic
        .properties
        .contains(CharPropFlags::WRITE_WITHOUT_RESPONSE)
    {
        WriteType::WithoutResponse
    } else {
        WriteType::WithResponse
    };
    let _ = peripheral.write(characteristic, &bytes, kind).await;
}

/// Resolves when the owner asks to stop or release; other commands are dropped
/// while no link exists.
async fn wait_interrupt(commands: &mut CommandRx) -> End {
    loop {
        match commands.recv().await {
            Some(BleCommand::Stop) | None => return End::Stop,
            Some(BleCommand::Release) => return End::Release,
            Some(BleCommand::Ota(request)) => {
                request.refuse("the pad is not connected over Bluetooth yet");
            }
            Some(_) => {}
        }
    }
}

/// Parse a Bluetooth address formatted as `AA:BB:CC:DD:EE:FF` (any case).
pub fn parse_ble_address(text: &str) -> Option<btleplug::api::BDAddr> {
    let mut bytes = [0u8; 6];
    let mut parts = text.trim().split(':');
    for slot in &mut bytes {
        *slot = u8::from_str_radix(parts.next()?, 16).ok()?;
    }
    if parts.next().is_some() {
        return None;
    }
    Some(btleplug::api::BDAddr::from(bytes))
}

/// The pad's Bluetooth address from the USB serial the app remembered: the
/// firmware advertises the base MAC plus 2 on the last octet.
pub fn ble_address_from_usb_serial(text: &str) -> Option<btleplug::api::BDAddr> {
    let mut bytes = parse_ble_address(text)?.into_inner();
    bytes[5] = bytes[5].wrapping_add(2);
    Some(btleplug::api::BDAddr::from(bytes))
}

/// Best remembered BLE address: explicit `pad_ble_addr` first, then the USB
/// serial (+2) fallback.
pub fn remembered_ble_address(
    ble_addr_file: &std::path::Path,
    usb_serial_file: &std::path::Path,
) -> Option<btleplug::api::BDAddr> {
    std::fs::read_to_string(ble_addr_file)
        .ok()
        .and_then(|text| parse_ble_address(&text))
        .filter(|addr| addr.into_inner() != [0; 6])
        .or_else(|| {
            std::fs::read_to_string(usb_serial_file)
                .ok()
                .and_then(|text| ble_address_from_usb_serial(&text))
        })
}

fn save_ble_address(ble_addr_file: &std::path::Path, address: &str) {
    let Some(parsed) = parse_ble_address(address) else {
        return;
    };
    if parsed.into_inner() == [0; 6] {
        return;
    }
    if let Some(parent) = ble_addr_file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(ble_addr_file, format!("{address}\n"));
}

async fn match_cached_pad(
    adapter: &btleplug::platform::Adapter,
    remembered: Option<btleplug::api::BDAddr>,
) -> Result<Option<(Peripheral, String)>, String> {
    for peripheral in adapter
        .peripherals()
        .await
        .map_err(|e| format!("scan: {e}"))?
    {
        let Ok(Some(props)) = peripheral.properties().await else {
            continue;
        };
        let addr_match = remembered.is_some_and(|addr| peripheral.address() == addr);
        if addr_match || is_pad(&props.services, props.local_name.as_deref()) {
            let name = props.local_name.unwrap_or_else(|| DEFAULT_NAME.into());
            return Ok(Some((peripheral, name)));
        }
    }
    Ok(None)
}

async fn find_pad(
    adapter: &btleplug::platform::Adapter,
    pad_id_file: &std::path::Path,
    ble_addr_file: &std::path::Path,
) -> Result<(Peripheral, String), String> {
    let remembered = remembered_ble_address(ble_addr_file, pad_id_file);
    // Check paired/cached devices first: a pad that is already HID-connected or
    // non-discoverably bonded does not broadcast pairing advertisements.
    if let Some(found) = match_cached_pad(adapter, remembered).await? {
        return Ok(found);
    }

    adapter
        .start_scan(ScanFilter::default())
        .await
        .map_err(|e| format!("scan: {e}"))?;
    let deadline = tokio::time::Instant::now() + SCAN_TIME;
    let result = loop {
        if let Some(found) = match_cached_pad(adapter, remembered).await? {
            break Ok(found);
        }
        if tokio::time::Instant::now() >= deadline {
            break Err("pad not found".to_string());
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    let _ = adapter.stop_scan().await;
    // A pad that is already connected to this computer (its keyboard side) does
    // not advertise, so a scan cannot see it. Windows still knows the address:
    // reach it directly using the saved BLE address or USB serial (+2).
    #[cfg(windows)]
    if result.is_err()
        && let Some(address) = remembered
        && let Ok(peripheral) = adapter
            .add_peripheral(&btleplug::platform::PeripheralId::from(address))
            .await
    {
        return Ok((peripheral, DEFAULT_NAME.into()));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ble_address_is_the_usb_serial_plus_two() {
        let address = ble_address_from_usb_serial("E0:72:A1:6C:F8:70\n").unwrap();
        assert_eq!(address.to_string().to_uppercase(), "E0:72:A1:6C:F8:72");
        assert!(ble_address_from_usb_serial("AA:BB").is_none());
        assert!(ble_address_from_usb_serial("E0:72:A1:6C:F8:70:01").is_none());
    }

    #[test]
    fn remembered_ble_address_prefers_saved_ble_addr_then_usb_serial() {
        let dir = std::env::temp_dir().join(format!("octopad-ble-addr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ble_file = dir.join("pad_ble_addr");
        let usb_file = dir.join("pad_usb_serial");

        assert_eq!(remembered_ble_address(&ble_file, &usb_file), None);

        std::fs::write(&usb_file, "E0:72:A1:6C:F8:70\n").unwrap();
        assert_eq!(
            remembered_ble_address(&ble_file, &usb_file)
                .unwrap()
                .to_string()
                .to_uppercase(),
            "E0:72:A1:6C:F8:72"
        );

        std::fs::write(&ble_file, "00:00:00:00:00:00\n").unwrap();
        assert_eq!(
            remembered_ble_address(&ble_file, &usb_file)
                .unwrap()
                .to_string()
                .to_uppercase(),
            "E0:72:A1:6C:F8:72"
        );

        save_ble_address(&ble_file, "aa:bb:cc:dd:ee:ff");
        assert_eq!(
            remembered_ble_address(&ble_file, &usb_file)
                .unwrap()
                .to_string()
                .to_uppercase(),
            "AA:BB:CC:DD:EE:FF"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pad_is_found_by_either_service_or_by_name() {
        assert!(is_pad(&[SERVICE], None));
        assert!(is_pad(&[LEGACY_SERVICE], Some("whatever")));
        assert!(is_pad(&[], Some(" octopad ")));
        assert!(!is_pad(&[], Some("Headphones")));
        assert!(!is_pad(&[], None));
    }

    #[test]
    fn directions_follow_the_firmware_names() {
        let ours = [
            (TX, CharPropFlags::NOTIFY | CharPropFlags::READ),
            (RX, CharPropFlags::WRITE_WITHOUT_RESPONSE),
        ];
        assert_eq!(
            pick_chars(&ours),
            Some(Chars {
                notify: TX,
                write: RX
            })
        );

        let legacy = [
            (LEGACY_WRITE, CharPropFlags::WRITE),
            (LEGACY_NOTIFY, CharPropFlags::NOTIFY),
        ];
        assert_eq!(
            pick_chars(&legacy),
            Some(Chars {
                notify: LEGACY_NOTIFY,
                write: LEGACY_WRITE
            })
        );
        // Reversed roles are not accepted.
        let wrong = [(TX, CharPropFlags::WRITE), (RX, CharPropFlags::NOTIFY)];
        assert_eq!(pick_chars(&wrong), None);
        assert_eq!(pick_chars(&[]), None);
    }

    #[test]
    fn a_notification_is_one_complete_reply_even_without_a_newline() {
        let info = "INFO:name=Pad,mode=DESKTOP,link=BLE,host=1,hosts=2,proto=2,app=1,version=2.10.1,caps=padtype,capson=";
        assert_eq!(notification_lines(info.as_bytes()), [info]);
        assert_eq!(
            notification_lines(b"HELLO:OCTOPAD:Pad:v2.10.1\0\0"),
            ["HELLO:OCTOPAD:Pad:v2.10.1"]
        );
    }

    #[test]
    fn newlines_inside_one_notification_are_still_split() {
        assert_eq!(
            notification_lines(b"TIMING:OK:25,250,450\n[HA] Button 1 -> HOLD\n"),
            ["TIMING:OK:25,250,450", "[HA] Button 1 -> HOLD"]
        );
        assert!(notification_lines(b"\0\0").is_empty());
    }
}
