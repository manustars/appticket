//! The conflicts the add-on reports: the devices of device groups that share their name with
//! another group, ignoring case, which it neither imports nor updates, since the one name it
//! lists cannot tell the groups apart. Each has a sentence in English and Italian that those who
//! manage add-ons can act on, within the limits of the add-on contract (`sdk/README.md`,
//! "Conflicts").

use hd_addon_sdk::Conflict;
use hd_addon_sdk::conflicts::{MAX_CONFLICTS, MAX_SENTENCE};

/// At most this many characters of a device's name in a sentence.
const DEVICE_SHOWN: usize = 100;
/// At most this many characters of a group's name in a sentence.
const GROUP_SHOWN: usize = 100;

/// A device in a group that shares its name with other groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InSharedName {
    /// The device's name, as MeshCentral shows it.
    pub device: String,
    /// Its group's name.
    pub group: String,
    /// How many other groups have the same name, ignoring case: one or more.
    pub others: usize,
}

/// The list of conflicts as the core takes it, in the order given: at most [`MAX_CONFLICTS`],
/// the last one counting the devices left out of the list when there are more.
pub fn report(found: &[InSharedName]) -> Vec<Conflict> {
    if found.len() <= MAX_CONFLICTS {
        return found.iter().map(InSharedName::to_conflict).collect();
    }
    let listed = MAX_CONFLICTS - 1;
    let more = found.len() - listed;
    let mut list: Vec<Conflict> = found[..listed]
        .iter()
        .map(InSharedName::to_conflict)
        .collect();
    list.push(Conflict::new([
        (
            "en",
            format!(
                "{more} more devices are in device groups that share their name with another, \
                 ignoring case, and are neither imported nor updated; the list shows the first \
                 {listed}."
            ),
        ),
        (
            "it",
            format!(
                "Altri {more} dispositivi sono in gruppi di dispositivi con lo stesso nome di un \
                 altro, senza distinguere maiuscole e minuscole, e non vengono né importati né \
                 aggiornati; l'elenco mostra i primi {listed}."
            ),
        ),
    ]));
    list
}

impl InSharedName {
    /// The conflict as the core takes it.
    pub fn to_conflict(&self) -> Conflict {
        let device = shown(&self.device, DEVICE_SHOWN);
        let group = shown(&self.group, GROUP_SHOWN);
        let (english, italian) = match self.others {
            0 | 1 => (
                "another device group has the same name".to_owned(),
                "un altro gruppo di dispositivi ha lo stesso nome".to_owned(),
            ),
            n => (
                format!("{n} other device groups have the same name"),
                format!("altri {n} gruppi di dispositivi hanno lo stesso nome"),
            ),
        };
        Conflict::new([
            (
                "en",
                shown(
                    &format!(
                        "The device {device} is in the device group {group}, and {english}, \
                         ignoring case. It is neither imported nor updated: give the groups \
                         different names in MeshCentral."
                    ),
                    MAX_SENTENCE,
                ),
            ),
            (
                "it",
                shown(
                    &format!(
                        "Il dispositivo {device} è nel gruppo di dispositivi {group}, e {italian}, \
                         senza distinguere maiuscole e minuscole. Non viene né importato né \
                         aggiornato: dare ai gruppi nomi diversi in MeshCentral."
                    ),
                    MAX_SENTENCE,
                ),
            ),
        ])
    }
}

/// `text` without control characters, each a space, cut to at most `max` characters, ending in
/// `…` when cut.
fn shown(text: &str, max: usize) -> String {
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if text.chars().count() <= max {
        return text;
    }
    let mut cut: String = text.chars().take(max - 1).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sentence(
        device: &str,
        group: &str,
        others: usize,
    ) -> std::collections::BTreeMap<String, String> {
        report(&[InSharedName {
            device: device.into(),
            group: group.into(),
            others,
        }])
        .remove(0)
        .sentence
    }

    #[test]
    fn a_conflict_names_the_device_and_its_group_in_english_and_italian() {
        let one = sentence("nas-01", "Brightfield offices", 1);
        assert_eq!(
            one["en"],
            "The device nas-01 is in the device group Brightfield offices, and another device \
             group has the same name, ignoring case. It is neither imported nor updated: give \
             the groups different names in MeshCentral."
        );
        assert_eq!(
            one["it"],
            "Il dispositivo nas-01 è nel gruppo di dispositivi Brightfield offices, e un altro \
             gruppo di dispositivi ha lo stesso nome, senza distinguere maiuscole e minuscole. \
             Non viene né importato né aggiornato: dare ai gruppi nomi diversi in MeshCentral."
        );
        let two = sentence("nas-01", "Lab", 2);
        assert!(
            two["en"]
                .contains(" Lab, and 2 other device groups have the same name, ignoring case. "),
            "{}",
            two["en"]
        );
        assert!(
            two["it"].contains(" Lab, e altri 2 gruppi di dispositivi hanno lo stesso nome, "),
            "{}",
            two["it"]
        );
    }

    #[test]
    fn a_sentence_keeps_within_the_limit_and_without_control_characters() {
        let long = sentence(&format!("nas\n{}", "d".repeat(300)), &"g".repeat(300), 1);
        for language in ["en", "it"] {
            let text = &long[language];
            assert!(text.chars().count() <= MAX_SENTENCE, "{text}");
            assert!(!text.chars().any(char::is_control), "{text}");
            assert!(text.contains(&format!("nas {}…", "d".repeat(95))), "{text}");
            assert!(
                text.contains(&format!(" {}… ", "g".repeat(99)))
                    || text.contains(&format!(" {}…,", "g".repeat(99))),
                "{text}"
            );
        }
    }

    #[test]
    fn a_list_keeps_within_the_limit_counting_the_devices_left_out() {
        let found: Vec<InSharedName> = (0..1200)
            .map(|i| InSharedName {
                device: format!("device-{i:04}"),
                group: "Lab".into(),
                others: 1,
            })
            .collect();
        let list = report(&found);
        assert_eq!(list.len(), MAX_CONFLICTS);
        assert!(list[998].sentence["en"].starts_with("The device device-0998 "));
        assert_eq!(
            list[999].sentence["en"],
            "201 more devices are in device groups that share their name with another, ignoring \
             case, and are neither imported nor updated; the list shows the first 999."
        );
        assert_eq!(
            list[999].sentence["it"],
            "Altri 201 dispositivi sono in gruppi di dispositivi con lo stesso nome di un altro, \
             senza distinguere maiuscole e minuscole, e non vengono né importati né aggiornati; \
             l'elenco mostra i primi 999."
        );
        assert_eq!(report(&found[..3]).len(), 3);
    }
}
