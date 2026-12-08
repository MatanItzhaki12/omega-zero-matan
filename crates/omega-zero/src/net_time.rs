//! The date, the time and the time zone, asked of the network at first boot.
//!
//! One plain HTTP request to ip-api.com answers both: its JSON gives the zone's offset from UTC
//! for where the handheld's address is, and the HTTP `Date` header gives the time, so the
//! clock is right even where network time (NTP) has not synced yet. Only the address the
//! request comes from is sent.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

use crate::json::Json;

/// Where the answer comes from: the offset only, which is all the JSON needs to carry.
const URL: &str = "http://ip-api.com/json/?fields=status,offset";

/// How long the request may take, in seconds: within the setup's wait for it.
const MAX_SECS: &str = "8";

/// The time and the zone the network gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetTime {
    /// Unix time when the answer was sent.
    pub utc: i64,
    /// The zone's offset from UTC, in minutes.
    pub offset_min: i16,
}

/// A lookup on its own thread, asked whether it is done each frame.
pub struct Lookup {
    answer: Receiver<Option<NetTime>>,
}

/// What a lookup has come to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Looked {
    Waiting,
    Found(NetTime),
    Failed,
}

impl Lookup {
    /// The lookup started. Off the handheld nothing is asked and it fails at once, so tests
    /// and the desktop never reach out.
    pub fn start() -> Lookup {
        let (tx, answer) = channel();
        if cfg!(feature = "device") {
            let asked = std::thread::Builder::new()
                .name("omega-net-time".into())
                .spawn(move || {
                    let _ = tx.send(ask());
                });
            if let Err(e) = asked {
                crate::log!("net time: no thread to ask on: {e}");
            }
        } else {
            let _ = tx.send(None);
        }
        Lookup { answer }
    }

    pub fn poll(&self) -> Looked {
        match self.answer.try_recv() {
            Ok(Some(found)) => Looked::Found(found),
            Ok(None) | Err(TryRecvError::Disconnected) => Looked::Failed,
            Err(TryRecvError::Empty) => Looked::Waiting,
        }
    }
}

fn ask() -> Option<NetTime> {
    let mut child = Command::new("curl")
        .args(["-s", "-i", "--max-time", MAX_SECS, URL])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    child.wait().ok()?;
    let found = parse(&out);
    if found.is_none() {
        crate::log!("net time: no answer from the network");
    }
    found
}

/// The time and zone in an HTTP answer, headers and all.
pub fn parse(answer: &str) -> Option<NetTime> {
    let (head, body) = answer
        .split_once("\r\n\r\n")
        .or_else(|| answer.split_once("\n\n"))?;
    let utc = head.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case("date")
            .then(|| http_date(value.trim()))
            .flatten()
    })?;
    let json = Json::parse(body.trim())?;
    if json.get("status")?.text()? != "success" {
        return None;
    }
    // a zone west of UTC is negative, which `Json::count` does not read
    let offset_secs = match json.get("offset")? {
        Json::Number(n) if n.fract() == 0.0 => *n as i64,
        _ => return None,
    };
    // no zone is more than 14 hours from UTC
    if offset_secs.abs() > 14 * 3600 {
        return None;
    }
    Some(NetTime {
        utc,
        offset_min: i16::try_from(offset_secs / 60).ok()?,
    })
}

/// An HTTP date, as `Sun, 06 Nov 1994 08:49:37 GMT`, in Unix time.
pub fn http_date(text: &str) -> Option<i64> {
    let mut parts = text.split_whitespace().skip(1);
    let day: i64 = parts.next()?.parse().ok()?;
    let month = match parts.next()? {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let year: i64 = parts.next()?.parse().ok()?;
    let mut clock = parts.next()?.split(':').map(str::parse::<i64>);
    let (h, m, s) = (
        clock.next()?.ok()?,
        clock.next()?.ok()?,
        clock.next()?.ok()?,
    );
    if parts.next()? != "GMT" || !(1..=31).contains(&day) || h > 23 || m > 59 || s > 60 {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + h * 3600 + m * 60 + s)
}

/// Days since 1970-01-01 of a date in the proleptic Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_http_date_reads_as_unix_time() {
        assert_eq!(
            http_date("Sun, 06 Nov 1994 08:49:37 GMT"),
            Some(784_111_777)
        );
        assert_eq!(http_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(
            http_date("Tue, 29 Feb 2028 12:00:00 GMT"),
            Some(1_835_438_400)
        );
        assert_eq!(http_date("Sun, 06 Nov 1994 08:49:37 PST"), None);
        assert_eq!(http_date("yesterday"), None);
    }

    #[test]
    fn an_answer_gives_the_time_and_the_zone() {
        let answer = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                      date: Sun, 06 Nov 1994 08:49:37 GMT\r\n\r\n\
                      {\"status\":\"success\",\"offset\":7200}";
        assert_eq!(
            parse(answer),
            Some(NetTime {
                utc: 784_111_777,
                offset_min: 120,
            })
        );
        let failed = answer.replace("success", "fail");
        assert_eq!(parse(&failed), None);
        assert_eq!(parse("HTTP/1.1 200 OK\r\n\r\n{}"), None);
        let west = answer.replace("7200", "-18000");
        assert_eq!(parse(&west).map(|t| t.offset_min), Some(-300));
    }
}
