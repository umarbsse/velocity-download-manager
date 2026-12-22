//! Queue schedules: when is a queue due to start or stop?

use vdm_proto::Schedule;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    /// 0 = Sunday … 6 = Saturday.
    pub weekday: u8,
}

impl LocalTime {
    /// A number that changes once per minute (used to fire each schedule once).
    pub fn minute_key(&self) -> i64 {
        ((((self.year as i64 * 13 + self.month as i64) * 32 + self.day as i64) * 24
            + self.hour as i64)
            * 60)
            + self.minute as i64
    }

    pub fn hhmm(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    pub fn date(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

pub fn local_now() -> LocalTime {
    // SAFETY: GetLocalTime fills the struct.
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    LocalTime {
        year: t.wYear,
        month: t.wMonth as u8,
        day: t.wDay as u8,
        hour: t.wHour as u8,
        minute: t.wMinute as u8,
        weekday: t.wDayOfWeek as u8,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    Start,
    Stop,
}

/// `HH:MM` with valid hour and minute (or empty).
pub fn valid_hhmm(s: &str) -> bool {
    if s.is_empty() {
        return true;
    }
    match s.split_once(':') {
        Some((h, m)) if h.len() == 2 && m.len() == 2 => {
            matches!((h.parse::<u8>(), m.parse::<u8>()), (Ok(h), Ok(m)) if h < 24 && m < 60)
        }
        _ => false,
    }
}

/// What the schedule asks for during the minute `now`.
pub fn due(s: &Schedule, now: &LocalTime) -> Vec<Due> {
    if !s.enabled {
        return Vec::new();
    }
    if !s.date.is_empty() && s.date != now.date() {
        return Vec::new();
    }
    if !s.days.is_empty() && !s.days.contains(&now.weekday) {
        return Vec::new();
    }
    let hm = now.hhmm();
    let mut out = Vec::new();
    if !s.start_time.is_empty() && s.start_time == hm {
        out.push(Due::Start);
    }
    if !s.stop_time.is_empty() && s.stop_time == hm {
        out.push(Due::Stop);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(weekday: u8, hour: u8, minute: u8) -> LocalTime {
        LocalTime {
            year: 2026,
            month: 12,
            day: 11,
            hour,
            minute,
            weekday,
        }
    }

    fn sched(start: &str, stop: &str, days: &[u8], date: &str) -> Schedule {
        Schedule {
            enabled: true,
            start_time: start.into(),
            stop_time: stop.into(),
            days: days.to_vec(),
            date: date.into(),
        }
    }

    #[test]
    fn daily_weekly_and_one_time_schedules() {
        let daily = sched("02:00", "07:30", &[], "");
        assert_eq!(due(&daily, &at(5, 2, 0)), vec![Due::Start]);
        assert_eq!(due(&daily, &at(1, 7, 30)), vec![Due::Stop]);
        assert!(due(&daily, &at(1, 2, 1)).is_empty());

        let weekends = sched("09:00", "", &[0, 6], "");
        assert_eq!(due(&weekends, &at(6, 9, 0)), vec![Due::Start]);
        assert!(due(&weekends, &at(3, 9, 0)).is_empty());

        let once = sched("23:15", "", &[], "2026-12-11");
        assert_eq!(due(&once, &at(5, 23, 15)), vec![Due::Start]);
        let mut other_day = at(5, 23, 15);
        other_day.day = 12;
        assert!(due(&once, &other_day).is_empty());

        let mut off = daily.clone();
        off.enabled = false;
        assert!(due(&off, &at(5, 2, 0)).is_empty());
    }

    #[test]
    fn time_validation_and_keys() {
        assert!(valid_hhmm("00:00") && valid_hhmm("23:59") && valid_hhmm(""));
        assert!(
            !valid_hhmm("24:00")
                && !valid_hhmm("7:30")
                && !valid_hhmm("12:60")
                && !valid_hhmm("ab:cd")
        );
        assert_ne!(at(1, 2, 0).minute_key(), at(1, 2, 1).minute_key());
        let now = local_now();
        assert!(now.year >= 2024 && now.weekday < 7);
    }
}
