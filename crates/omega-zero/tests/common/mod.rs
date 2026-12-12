#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use omega_power::{Battery, Charge, LedState, Motor, Platform, Power, SimPlatform};
use omega_retro::{ButtonMask, MockCore, RetroCore};
use omega_store::{write_app_state, AppState, Platform as CartPlatform};
use omega_zero::app::App;
use omega_zero::persist::Snapshot;
use omega_zero::session::Session;
use tempfile::TempDir;

pub type Loaded = Arc<Mutex<Option<Vec<u8>>>>;

static CORE_LOCK: Mutex<()> = Mutex::new(());

pub fn core_lock() -> MutexGuard<'static, ()> {
    CORE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn free_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .expect("loopback would not give out a port")
        .local_addr()
        .expect("a bound listener with no address")
        .port()
}

static LINK_PORT_LOCK: Mutex<()> = Mutex::new(());

thread_local! {
    static HOLDS_LINK_PORT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The link port, held for as long as a test might open a real link on it. A test that
/// already holds it can ask again: only the first hold on a thread locks.
pub struct LinkPort(Option<MutexGuard<'static, ()>>);

impl Drop for LinkPort {
    fn drop(&mut self) {
        if self.0.is_some() {
            HOLDS_LINK_PORT.with(|h| h.set(false));
        }
    }
}

thread_local! {
    static TEST_HOLD: std::cell::RefCell<Option<LinkPort>> = const { std::cell::RefCell::new(None) };
}

/// Holds the link port until the calling test's thread ends, for a test that sets up a game
/// any A on the link screen could open a real link from.
pub fn hold_link_port() {
    let held = link_port_lock();
    if held.0.is_some() {
        TEST_HOLD.with(|h| *h.borrow_mut() = Some(held));
    }
}

pub fn link_port_lock() -> LinkPort {
    if HOLDS_LINK_PORT.with(std::cell::Cell::get) {
        return LinkPort(None);
    }
    let guard = LINK_PORT_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    wait_for_the_port_to_close();
    HOLDS_LINK_PORT.with(|h| h.set(true));
    LinkPort(Some(guard))
}

/// The last holder's host can outlive its test by a poll of its cancel, still listening. A
/// join's connect completes in the listener's backlog without anyone accepting it, so a join
/// in the next test would link to it. Wait for it to close.
fn wait_for_the_port_to_close() {
    let port = omega_zero::link_start::link_port();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::net::TcpListener::bind((omega_zero::link_start::HOST_ADDR, port)).is_err()
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub fn tmp_root_with_carts(stems: &[&str]) -> TempDir {
    let d = tmp_root();
    for stem in stems {
        let mut rom = vec![0u8; 0x100];
        let title = stem.to_uppercase();
        rom[0xa0..0xa0 + title.len()].copy_from_slice(title.as_bytes());
        std::fs::write(rom_path(&d, stem), rom).expect("write rom");
    }
    d
}

pub fn tmp_root_with_gb_carts(stems: &[&str]) -> TempDir {
    let d = tmp_root();
    for stem in stems {
        let title = stem.to_uppercase();
        write_gb_cart(&d, stem, &title[..title.len().min(11)]);
    }
    d
}

pub fn write_gb_cart(d: &TempDir, stem: &str, title: &str) {
    assert!(
        title.len() <= 11,
        "a Game Boy header title is eleven bytes, and {title:?} is longer"
    );
    let mut rom = vec![0u8; 0x150];
    rom[0x134..0x134 + title.len()].copy_from_slice(title.as_bytes());
    std::fs::write(cart_path(d, CartPlatform::Gb, stem), rom).expect("write rom");
}

pub fn tmp_root_with_real_carts(stems: &[&str]) -> TempDir {
    let d = tmp_root();
    for stem in stems {
        std::fs::write(rom_path(&d, stem), gba_rom()).expect("write rom");
    }
    d
}

fn tmp_root() -> TempDir {
    let d = tempfile::tempdir().expect("tempdir");
    for sub in omega_zero::root::DIRS {
        std::fs::create_dir(d.path().join(sub)).expect("create content dir");
    }
    d
}

fn rom_path(d: &TempDir, stem: &str) -> PathBuf {
    cart_path(d, CartPlatform::Gba, stem)
}

fn cart_path(d: &TempDir, platform: CartPlatform, stem: &str) -> PathBuf {
    d.path()
        .join("Games")
        .join(platform.dir_name())
        .join(format!("{stem}.{}", platform.extensions()[0]))
}

pub fn write_retail_header(d: &TempDir, stem: &str, title: &str, code: &str) {
    let mut rom = vec![0u8; 0x100];
    rom[3] = 0xEA;
    rom[0xa0..0xa0 + title.len()].copy_from_slice(title.as_bytes());
    rom[0xac..0xac + code.len()].copy_from_slice(code.as_bytes());
    rom[0xb2] = 0x96;
    std::fs::write(rom_path(d, stem), rom).expect("write rom");
}

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn vendored_core() -> Option<PathBuf> {
    let p = omega_retro::host_core(&repo_root().join("vendor"), "mgba");
    p.exists().then_some(p)
}

pub fn real_bios() -> Option<PathBuf> {
    let p = repo_root().join("sdcard/BIOS/gba_bios.bin");
    p.exists().then_some(p)
}

pub fn logo_rom() -> Option<Vec<u8>> {
    let logo = std::fs::read_dir(repo_root().join("sdcard/Games/GBA"))
        .ok()?
        .find_map(|e| {
            let p = e.ok()?.path();
            let rom = (p.extension()? == "gba").then(|| std::fs::read(&p).ok())??;
            (rom.get(4..8)? == [0x24, 0xff, 0xae, 0x51]).then(|| rom[4..0xa0].to_vec())
        })?;
    let mut rom = gba_rom();
    rom[4..0xa0].copy_from_slice(&logo);
    Some(rom)
}

pub fn mostly_lit(frame: &[u8]) -> bool {
    let lit = frame
        .chunks(4)
        .filter(|p| p[0] > 0x40 && p[1] > 0x40 && p[2] > 0x40)
        .count();
    lit * 2 > (omega_retro::GBA_W * omega_retro::GBA_H) as usize
}

pub fn gba_rom() -> Vec<u8> {
    const CODE: [u32; 15] = [
        0xe3a00404, 0xe3a01c04, 0xe3811003, 0xe5801000, 0xe3a02406, 0xe3a03000, 0xe1d040b6,
        0xe35400a0, 0x1afffffc, 0xe2833001, 0xe1c230b0, 0xe1d040b6, 0xe35400a0, 0x0afffffc,
        0xeafffff6,
    ];
    let mut rom = vec![0u8; 0x8000];
    rom[0..4].copy_from_slice(&0xea00002eu32.to_le_bytes());
    rom[0xa0..0xac].copy_from_slice(b"OMEGA TEST\0\0");
    rom[0xac..0xb0].copy_from_slice(b"OMTE");
    rom[0xb0..0xb2].copy_from_slice(b"00");
    rom[0xb2] = 0x96;
    let sum = rom[0xa0..0xbd].iter().fold(0u8, |a, b| a.wrapping_add(*b));
    rom[0xbd] = 0u8.wrapping_sub(sum).wrapping_sub(0x19);
    for (i, w) in CODE.iter().enumerate() {
        let o = 0xc0 + i * 4;
        rom[o..o + 4].copy_from_slice(&w.to_le_bytes());
    }
    rom
}

pub fn write_real_cart_as(d: &TempDir, stem: &str, title: &str, code: &str) {
    let mut rom = gba_rom();
    rom[0xa0..0xac].fill(0);
    rom[0xa0..0xa0 + title.len()].copy_from_slice(title.as_bytes());
    rom[0xac..0xac + code.len()].copy_from_slice(code.as_bytes());
    let sum = rom[0xa0..0xbd].iter().fold(0u8, |a, b| a.wrapping_add(*b));
    rom[0xbd] = 0u8.wrapping_sub(sum).wrapping_sub(0x19);
    std::fs::write(rom_path(d, stem), rom).expect("write rom");
}

pub struct StubSnapshot {
    pub state: Vec<u8>,
    pub sav: Option<Vec<u8>>,
    pub thumb: Option<Vec<u8>>,
    pub loaded: Loaded,
}

impl StubSnapshot {
    pub fn boxed() -> Box<dyn Snapshot> {
        StubSnapshot::pair().0
    }

    pub fn pair() -> (Box<dyn Snapshot>, Loaded) {
        let loaded = Loaded::default();
        let stub = StubSnapshot {
            state: vec![9u8; 1024],
            sav: None,
            thumb: Some(b"png".to_vec()),
            loaded: loaded.clone(),
        };
        (Box::new(stub), loaded)
    }
}

impl Snapshot for StubSnapshot {
    fn state(&self) -> Option<Vec<u8>> {
        Some(self.state.clone())
    }

    fn save_ram(&self) -> Option<Vec<u8>> {
        self.sav.clone()
    }

    fn thumb(&self) -> Option<Vec<u8>> {
        self.thumb.clone()
    }

    fn load(&self, state: Vec<u8>) {
        *self.loaded.lock().expect("loaded") = Some(state);
    }
}

#[derive(Clone, Default)]
pub struct CoreSnapshot(Arc<Mutex<MockCore>>);

impl CoreSnapshot {
    pub fn new() -> Self {
        let core = CoreSnapshot::default();
        core.with(|c| c.load(Path::new("unused")).expect("load"));
        core
    }

    pub fn boxed(&self) -> Box<dyn Snapshot> {
        Box::new(self.clone())
    }

    pub fn run_frame(&self) {
        self.with(|c| c.run_frame(ButtonMask::default()));
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.with(|c| c.serialize().expect("serialize"))
    }

    fn with<T>(&self, f: impl FnOnce(&mut MockCore) -> T) -> T {
        f(&mut self.0.lock().expect("core"))
    }
}

impl Snapshot for CoreSnapshot {
    fn state(&self) -> Option<Vec<u8>> {
        Some(self.bytes())
    }

    fn save_ram(&self) -> Option<Vec<u8>> {
        None
    }

    fn thumb(&self) -> Option<Vec<u8>> {
        Some(b"png".to_vec())
    }

    fn load(&self, state: Vec<u8>) {
        self.with(|c| c.unserialize(&state).expect("unserialize"));
    }

    fn reset(&self) {
        self.with(omega_retro::RetroCore::reset);
    }
}

#[derive(Clone, Default)]
pub struct Clock(Arc<AtomicI64>);

impl Clock {
    pub fn at(secs: i64) -> Self {
        Clock(Arc::new(AtomicI64::new(secs)))
    }

    pub fn get(&self) -> i64 {
        self.0.load(Ordering::Relaxed)
    }

    pub fn advance(&self, secs: i64) {
        self.0.fetch_add(secs, Ordering::Relaxed);
    }
}

pub struct StubPlatform {
    backlight: Arc<AtomicU8>,
    root: PathBuf,
    clock: Clock,
    charge: Arc<AtomicU8>,
    percent: Arc<AtomicU8>,
    led: Arc<AtomicU8>,
    led_writes: Arc<AtomicUsize>,
    headphones: Arc<std::sync::atomic::AtomicBool>,
}

pub fn led_code(state: LedState) -> u8 {
    match state {
        LedState::Off => 0,
        LedState::Running => 1,
        LedState::Low => 2,
        LedState::Charging => 3,
        LedState::Charged => 4,
    }
}

pub const CLOCK_IS_SET: i64 = 1_786_568_000;

pub fn panel(root: &Path, timeout: Duration) -> (Power, Arc<AtomicU8>) {
    let (power, backlight, _, _, _) = rig_with_charge(root, timeout, CLOCK_IS_SET, 0, 50);
    (power, backlight)
}

pub fn panel_with_battery(
    root: &Path,
    timeout: Duration,
    charge: u8,
    percent: u8,
) -> (Power, Arc<AtomicU8>) {
    let (power, backlight, _, _, _) = rig_with_charge(root, timeout, CLOCK_IS_SET, charge, percent);
    (power, backlight)
}

fn rig(root: &Path, timeout: Duration, secs: i64) -> (Power, Arc<AtomicU8>, Clock) {
    let (power, backlight, clock, _, _) = rig_with_charge(root, timeout, secs, 0, 50);
    (power, backlight, clock)
}

fn rig_with_charge(
    root: &Path,
    timeout: Duration,
    secs: i64,
    charge: u8,
    percent: u8,
) -> (Power, Arc<AtomicU8>, Clock, Arc<AtomicU8>, Arc<AtomicU8>) {
    let (power, backlight, clock, charge, percent, _led, _led_writes) =
        rig_with_led(root, timeout, secs, charge, percent);
    (power, backlight, clock, charge, percent)
}

#[allow(clippy::type_complexity)]
fn rig_with_led(
    root: &Path,
    timeout: Duration,
    secs: i64,
    charge: u8,
    percent: u8,
) -> (
    Power,
    Arc<AtomicU8>,
    Clock,
    Arc<AtomicU8>,
    Arc<AtomicU8>,
    Arc<AtomicU8>,
    Arc<AtomicUsize>,
) {
    let backlight = Arc::new(AtomicU8::new(0));
    let clock = Clock::at(secs);
    let charge = Arc::new(AtomicU8::new(charge));
    let percent = Arc::new(AtomicU8::new(percent));
    let led = Arc::new(AtomicU8::new(u8::MAX));
    let led_writes = Arc::new(AtomicUsize::new(0));
    let platform = StubPlatform {
        backlight: backlight.clone(),
        root: root.to_path_buf(),
        clock: clock.clone(),
        charge: charge.clone(),
        percent: percent.clone(),
        led: led.clone(),
        led_writes: led_writes.clone(),
        headphones: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    (
        Power::new(Box::new(platform), timeout),
        backlight,
        clock,
        charge,
        percent,
        led,
        led_writes,
    )
}

pub fn session_with_platform(root: &Path) -> (Session, Motor) {
    clocked(root);
    let platform = SimPlatform::at(root.to_path_buf());
    let motor = platform.motor();
    let mut session = Session::boot(root.to_path_buf());
    session
        .app_mut()
        .set_power(Power::new(Box::new(platform), Duration::from_secs(300)));
    (session, motor)
}

pub fn app_booting_with_clock(root: &Path) -> (App, Clock) {
    app_booting_at(root, 0)
}

pub fn app_booting_at(root: &Path, secs: i64) -> (App, Clock) {
    let mut a = App::boot(root);
    let (power, _, clock) = rig(root, Duration::from_secs(60), secs);
    a.set_power(power);
    (a, clock)
}

impl Platform for StubPlatform {
    fn set_backlight(&mut self, step: u8) {
        self.backlight.store(step, Ordering::Relaxed);
    }

    fn charge(&self) -> Charge {
        match self.charge.load(Ordering::Relaxed) {
            1 => Charge::Discharging,
            2 => Charge::Charging,
            3 => Charge::Full,
            _ => Charge::Unknown,
        }
    }

    fn battery(&self) -> Option<Battery> {
        Some(Battery {
            percent: self.percent.load(Ordering::Relaxed),
            charge: self.charge(),
        })
    }

    fn set_led(&mut self, state: LedState) {
        self.led.store(led_code(state), Ordering::Relaxed);
        self.led_writes.fetch_add(1, Ordering::Relaxed);
    }

    fn restart(&mut self) -> ! {
        panic!("the stub platform never powers off")
    }

    fn poweroff(&mut self) -> ! {
        panic!("the stub platform never powers off")
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn now(&self) -> i64 {
        self.clock.get()
    }

    fn set_clock(&mut self, secs: i64) {
        self.clock.0.store(secs, Ordering::Relaxed);
    }

    fn set_rumble(&mut self, _strength: u16) {}

    fn headphones(&self) -> bool {
        self.headphones.load(Ordering::Relaxed)
    }
}

pub fn clocked(root: &Path) {
    let mut s = omega_store::read_app_state(root);
    s.clock_set = true;
    write_app_state(root, &s).expect("write omega-zero.state");
}

pub fn boot(root: &Path) -> App {
    clocked(root);
    App::boot(root)
}

pub fn app_playing_in(root: &Path, stem: &str) -> App {
    app_playing_with(root, stem, StubSnapshot::boxed())
}

pub fn app_playing_with_jack(root: &Path, stem: &str) -> (App, Arc<std::sync::atomic::AtomicBool>) {
    let mut a = app_playing_with(root, stem, StubSnapshot::boxed());
    let jack = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let platform = StubPlatform {
        backlight: Arc::new(AtomicU8::new(0)),
        root: root.to_path_buf(),
        clock: Clock::at(CLOCK_IS_SET),
        charge: Arc::new(AtomicU8::new(0)),
        percent: Arc::new(AtomicU8::new(50)),
        led: Arc::new(AtomicU8::new(u8::MAX)),
        led_writes: Arc::new(AtomicUsize::new(0)),
        headphones: jack.clone(),
    };
    a.set_power(Power::new(Box::new(platform), Duration::from_secs(300)));
    (a, jack)
}

pub fn app_playing_with_charge(root: &Path, stem: &str) -> (App, Arc<AtomicU8>, Arc<AtomicU8>) {
    let mut a = app_playing_with(root, stem, StubSnapshot::boxed());
    let (power, _backlight, _clock, charge, percent) =
        rig_with_charge(root, Duration::from_secs(60), 0, 1, 50);
    a.set_power(power);
    (a, charge, percent)
}

pub fn app_playing_with_led(
    root: &Path,
    stem: &str,
) -> (
    App,
    Arc<AtomicU8>,
    Arc<AtomicU8>,
    Arc<AtomicU8>,
    Arc<AtomicUsize>,
) {
    let mut a = app_playing_with(root, stem, StubSnapshot::boxed());
    let (power, _backlight, _clock, charge, percent, led, led_writes) =
        rig_with_led(root, Duration::from_secs(60), 0, 1, 50);
    a.set_power(power);
    (a, charge, percent, led, led_writes)
}

pub fn app_in_switcher(root: &Path, stem: &str) -> App {
    let mut a = app_playing_in(root, stem);
    a.apply(omega_input::Action::Polaroids);
    a
}

pub fn app_playing_with_volume(root: &Path, volume: u8) -> App {
    seated(
        root,
        StubSnapshot::boxed(),
        AppState {
            cart: Some("Emerald".to_string()),
            volume,
            clock_set: true,
            utc_offset_min: 0,
            ..Default::default()
        },
    )
}

/// Emerald in play from a card whose state is otherwise `state`.
pub fn app_playing_as(root: &Path, state: AppState) -> App {
    seated(
        root,
        StubSnapshot::boxed(),
        AppState {
            cart: Some("Emerald".to_string()),
            clock_set: true,
            utc_offset_min: 0,
            ..state
        },
    )
}

pub fn app_playing_with(root: &Path, stem: &str, snapshot: Box<dyn Snapshot>) -> App {
    seated(
        root,
        snapshot,
        AppState {
            cart: Some(stem.to_string()),
            clock_set: true,
            utc_offset_min: 0,
            ..Default::default()
        },
    )
}

fn seated(root: &Path, snapshot: Box<dyn Snapshot>, state: AppState) -> App {
    write_app_state(root, &state).expect("write omega-zero.state");
    let mut a = App::boot(root);
    a.set_snapshot(snapshot);
    a.on_core_ready();
    for _ in 0..120 {
        a.update(1.0 / 60.0);
    }
    a
}

/// From Settings, open SHELF and stop with the cursor on `row`: Theme and Labels are reached
/// there. Each press is a press and a release; the panel's slide is finished.
pub fn to_shelf_row(a: &mut App, row: omega_zero::options::OptionRow) {
    use omega_input::{Action, Btn};
    let press = |a: &mut App, b: Btn| {
        a.apply(Action::GbaDown(b));
        a.apply(Action::GbaUp(b));
    };
    assert!(a.settings_row().is_some(), "Settings is not open");
    for _ in 0..omega_ui::SettingsRow::ALL.len() {
        if a.settings_row() == Some(omega_ui::SettingsRow::Shelf) {
            break;
        }
        press(a, Btn::Down);
    }
    assert_eq!(a.settings_row(), Some(omega_ui::SettingsRow::Shelf));
    press(a, Btn::A);
    a.finish_slide();
    for _ in 0..16 {
        if shelf_row(a) == Some(row) {
            return;
        }
        press(a, Btn::Down);
    }
    panic!("SHELF has no {row:?}");
}

/// The row lit on SHELF, none where SHELF is not up.
pub fn shelf_row(a: &App) -> Option<omega_zero::options::OptionRow> {
    let view = a.options_view()?;
    (view.title == "SHELF").then(|| view.lines[view.lit].0)
}

/// First boot's setup taken offline up to its clock: CONTINUE OFFLINE, which NETWORK comes up
/// on.
pub fn setup_to_clock(a: &mut App) {
    use omega_zero::app::Phase;
    assert!(
        matches!(a.phase(), Phase::Network(s) if s.setup),
        "first boot is not on NETWORK: {:?}",
        a.phase()
    );
    a.apply(omega_input::Action::GbaDown(omega_input::Btn::A));
    a.finish_slide();
    assert!(
        matches!(a.phase(), Phase::SetClock { .. }),
        "CONTINUE OFFLINE did not reach the clock: {:?}",
        a.phase()
    );
}

/// The setup's clock confirmed and the name offered kept: on to the shelf.
pub fn setup_from_clock(a: &mut App) {
    use omega_zero::app::Phase;
    a.confirm_clock();
    a.finish_slide();
    assert!(
        matches!(a.phase(), Phase::Options(s) if s.page == omega_zero::options::OptionsPage::SetupName),
        "the clock did not go on to the name: {:?}",
        a.phase()
    );
    a.apply(omega_input::Action::GbaDown(omega_input::Btn::A));
    a.finish_slide();
}

/// First boot's whole setup, offline, the clock and the name as offered.
pub fn through_setup(a: &mut App) {
    setup_to_clock(a);
    setup_from_clock(a);
}
