//! The tray menu as plain data, for the platforms that draw it themselves
//! (Windows). Linux builds the same entries with `ksni`'s menu types.

use super::model::{Command, STATUSES, TrayModel};
use crate::i18n::tr;

const ID_TOGGLE: u16 = 1;
const ID_MUTE: u16 = 2;
const ID_START_MINIMIZED: u16 = 3;
const ID_QUIT: u16 = 4;
/// Statuses take consecutive ids, in [`STATUSES`] order.
const ID_STATUS: u16 = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Item {
        id: u16,
        label: &'static str,
        checked: bool,
        /// One of a group where exactly one is checked.
        radio: bool,
    },
    Separator,
    Submenu {
        label: &'static str,
        enabled: bool,
        entries: Vec<Entry>,
    },
}

fn item(id: u16, label: &'static str, checked: bool) -> Entry {
    Entry::Item {
        id,
        label,
        checked,
        radio: false,
    }
}

pub fn entries(m: &TrayModel) -> Vec<Entry> {
    let statuses = (ID_STATUS..)
        .zip(STATUSES)
        .map(|(id, s)| Entry::Item {
            id,
            label: s.label(),
            checked: s == m.status,
            radio: true,
        })
        .collect();
    vec![
        item(ID_TOGGLE, m.toggle_label(), false),
        Entry::Separator,
        Entry::Submenu {
            label: tr("Status"),
            enabled: m.logged_in,
            entries: statuses,
        },
        item(ID_MUTE, tr("Mute notifications"), m.muted),
        item(
            ID_START_MINIMIZED,
            tr("Start minimized to tray"),
            m.start_minimized,
        ),
        Entry::Separator,
        item(ID_QUIT, tr("Quit Ferrocord"), false),
    ]
}

/// What the picked entry asks for.
pub fn command(id: u16) -> Option<Command> {
    match id {
        ID_TOGGLE => Some(Command::Toggle),
        ID_MUTE => Some(Command::ToggleMute),
        ID_START_MINIMIZED => Some(Command::ToggleStartMinimized),
        ID_QUIT => Some(Command::Quit),
        id => id
            .checked_sub(ID_STATUS)
            .and_then(|i| STATUSES.get(usize::from(i)))
            .map(|s| Command::SetStatus(*s)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::model::Presence;

    fn ids(entries: &[Entry], out: &mut Vec<u16>) {
        for e in entries {
            match e {
                Entry::Item { id, .. } => out.push(*id),
                Entry::Submenu { entries, .. } => ids(entries, out),
                Entry::Separator => {}
            }
        }
    }

    #[test]
    fn every_entry_maps_to_a_command() {
        let mut all = Vec::new();
        ids(&entries(&TrayModel::default()), &mut all);
        use Presence::*;
        assert_eq!(
            all.iter().map(|i| command(*i)).collect::<Vec<_>>(),
            [
                Command::Toggle,
                Command::SetStatus(Online),
                Command::SetStatus(Idle),
                Command::SetStatus(Dnd),
                Command::SetStatus(Offline),
                Command::ToggleMute,
                Command::ToggleStartMinimized,
                Command::Quit,
            ]
            .map(Some)
        );
        assert_eq!(command(0), None);
        assert_eq!(command(99), None);
    }

    #[test]
    fn entries_follow_the_model() {
        let m = TrayModel {
            status: Presence::Dnd,
            muted: true,
            ..Default::default()
        };
        let menu = entries(&m);
        let Entry::Submenu {
            enabled, entries, ..
        } = &menu[2]
        else {
            panic!("status submenu");
        };
        assert!(!enabled, "signed out");
        assert!(matches!(entries[2], Entry::Item { checked: true, .. }));
        assert!(matches!(menu[3], Entry::Item { checked: true, .. }));
        assert!(matches!(menu[4], Entry::Item { checked: false, .. }));
    }
}
