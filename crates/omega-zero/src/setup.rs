//! First boot: Wi-Fi, the date and time, RetroAchievements and the handheld's name, before
//! the shelf.
//!
//! NETWORK comes up first, with Wi-Fi and network time on and CONTINUE OFFLINE above the
//! networks. A network joined, DATE & TIME waits up to `TIME_WAIT_MS` for the network to give
//! the time and the zone (`net_time`) and skips the clock when it does; otherwise, and offline,
//! the clock asks. Online, RETROACHIEVEMENTS offers to sign in or skip. Last, YOUR NAME keeps
//! the name the handheld goes by, the RetroAchievements user's or omega-zero's, or another
//! typed: it is stored once, for online rooms and friends alike.
//!
//! The steps after NETWORK are option panels (`OptionsPage::is_setup`), so they draw, and type,
//! as any panel does. The setup is done once the state says the clock is set.

use omega_input::{Action, Btn, Millis};

use crate::app::{App, Phase};
use crate::nav::Dir;
use crate::net_time::{Looked, Lookup, NetTime};
use crate::options::{OptionRow, OptionsPage, OptionsScreen};
use crate::screens::clock::clock_screen;
use crate::wifi_screen::WifiScreen;

/// How long DATE & TIME waits for the network's time before the clock asks.
pub const TIME_WAIT_MS: Millis = 10_000;

impl App {
    /// First boot's setup is under way: the clock has not been set yet.
    pub fn in_setup(&self) -> bool {
        !self.state.clock_set
    }

    /// The setup's first step: NETWORK, with Wi-Fi and network time on, or the clock where
    /// the handheld has no Wi-Fi.
    pub(crate) fn begin_setup(&mut self) {
        if !self.wifi.present() {
            self.phase = clock_screen(self.utc_secs(), self.state.utc_offset_min, false);
            return;
        }
        let now = self.now();
        self.wifi.set_enabled(true, now);
        self.wifi.set_ntp(true);
        self.state.wifi = true;
        self.phase = Phase::Network(WifiScreen::for_setup());
    }

    /// CONTINUE OFFLINE: the clock asks.
    pub(crate) fn setup_offline(&mut self) {
        self.setup_clock(Dir::Deeper);
    }

    fn setup_clock(&mut self, dir: Dir) {
        self.setup_time = None;
        let to = clock_screen(self.utc_secs(), self.state.utc_offset_min, false);
        self.go(to, dir);
    }

    /// Each frame of the setup: a network joined moves it on to the time, the network's time
    /// waited for, and a sign-in that went through moves it on to the name.
    pub(crate) fn tick_setup(&mut self, now: Millis) {
        if !self.in_setup() {
            return;
        }
        match &self.phase {
            Phase::Network(screen) if screen.setup && screen.typing.is_none() && self.online() => {
                self.setup_time = Some((Lookup::start(), now));
                self.open_setup(OptionsPage::SetupTime);
            }
            Phase::Options(screen) if screen.page == OptionsPage::SetupTime => {
                self.wait_for_time(now);
            }
            Phase::Options(screen)
                if screen.page == OptionsPage::SetupCheevos
                    && screen.typing.is_none()
                    && self.cheevos.signed_in.is_some() =>
            {
                self.open_setup(OptionsPage::SetupName);
            }
            _ => {}
        }
    }

    /// One of the setup's panels, on its first row; on YOUR NAME, on Continue, so A keeps the
    /// name offered.
    fn open_setup(&mut self, page: OptionsPage) {
        let mut screen = OptionsScreen::new(page);
        if page == OptionsPage::SetupName {
            screen.row = OptionRow::SetupDone;
        }
        self.go(Phase::Options(screen), Dir::Deeper);
    }

    /// DATE & TIME's wait: the network's time and zone taken when they come, the clock asked
    /// for when they do not in time.
    fn wait_for_time(&mut self, now: Millis) {
        let looked = match &self.setup_time {
            Some((lookup, since)) => match lookup.poll() {
                Looked::Waiting if now.saturating_sub(*since) >= TIME_WAIT_MS => Looked::Failed,
                looked => looked,
            },
            None => Looked::Failed,
        };
        match looked {
            Looked::Waiting => {}
            Looked::Found(time) => {
                self.setup_time = None;
                self.take_net_time(time);
                self.after_clock();
            }
            Looked::Failed => self.setup_clock(Dir::Deeper),
        }
    }

    /// The network's time and zone kept: the clock set from it unless network time already
    /// has, and the zone followed.
    fn take_net_time(&mut self, time: NetTime) {
        if !self.wifi.status().ntp_synced {
            if let Some(power) = &mut self.power {
                power.set_clock(time.utc);
            }
        }
        self.state.utc_offset_min = time.offset_min;
        crate::time_zone::follow(time.offset_min);
        self.persist();
    }

    /// The clock set, by the network or by hand: RETROACHIEVEMENTS online, YOUR NAME offline.
    pub(crate) fn after_clock(&mut self) {
        match self.online() {
            true => self.open_setup(OptionsPage::SetupCheevos),
            false => self.open_setup(OptionsPage::SetupName),
        }
    }

    /// A press on one of the setup's panels: no going back from any of them.
    pub(crate) fn setup_press(&mut self, row: OptionRow, action: Action) {
        if action != Action::GbaDown(Btn::A) {
            return;
        }
        match row {
            OptionRow::SetupSignIn => self.open_sign_in(),
            OptionRow::SetupSkip => self.open_setup(OptionsPage::SetupName),
            OptionRow::OnlineName => self.open_online_name(),
            OptionRow::SetupDone => self.finish_setup(),
            _ => {}
        }
    }

    /// YOUR NAME's Continue: the name stored, the clock taken as set, and the shelf.
    fn finish_setup(&mut self) {
        if self.state.online_name.is_empty() {
            self.state.online_name = omega_store::online_name(&self.online_name());
        }
        self.state.clock_set = true;
        self.persist();
        self.start();
    }
}
