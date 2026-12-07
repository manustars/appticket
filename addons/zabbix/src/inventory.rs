//! Zabbix's host inventory, of which the add-on reads only what came from the device: the fields
//! an item fills (the item's `inventory_link`) while the host's inventory is automatic. A field
//! nothing fills was typed by hand, or copied from another host, and may say anything; with the
//! inventory manual or off, no item fills any.

use serde_json::Value;

/// `inventory_mode` of a host whose items fill its inventory; `0` is manual and `-1` off.
pub const AUTOMATIC: &str = "1";

/// A field of Zabbix's host inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InventoryField {
    /// The number an item's `inventory_link` gives it.
    pub link: u8,
    /// Its property in `selectInventory`.
    pub name: &'static str,
    /// As Zabbix's frontend names it in English and in its Italian translation.
    pub en: &'static str,
    pub it: &'static str,
}

const fn field(link: u8, name: &'static str, en: &'static str, it: &'static str) -> InventoryField {
    InventoryField { link, name, en, it }
}

/// The OS field, which the asset kind by operating system reads too.
pub const OS: InventoryField = field(5, "os", "OS", "OS");

/// The fields of Zabbix 7.0's inventory that the live details show, in its order, which is that of
/// `inventory_link`, named as Zabbix's frontend names them in English and in Italian. Left out,
/// even when an item fills them: the serial numbers, which the catalog has, and the MAC addresses,
/// which the live details of the MeshCentral add-on do not carry either; and the contact person
/// and the points of contact (`contact`, `poc_1_*`, `poc_2_*`), which are a person's details
/// rather than the device's.
pub const FIELDS: [InventoryField; 51] = [
    field(1, "type", "Type", "Tipo"),
    field(
        2,
        "type_full",
        "Type (Full details)",
        "Tipo (dettagli completi)",
    ),
    field(3, "name", "Name", "Nome"),
    field(4, "alias", "Alias", "Alias"),
    OS,
    field(6, "os_full", "OS (Full details)", "OS (Dettagli completi)"),
    field(7, "os_short", "OS (Short)", "OS (Breve)"),
    field(10, "tag", "Tag", "Tag"),
    field(11, "asset_tag", "Asset tag", "Tag attività"),
    field(14, "hardware", "Hardware", "Hardware"),
    field(
        15,
        "hardware_full",
        "Hardware (Full details)",
        "Hardware (Dettagli completi)",
    ),
    field(16, "software", "Software", "Software"),
    field(
        17,
        "software_full",
        "Software (Full details)",
        "Software (dettagli completi)",
    ),
    field(
        18,
        "software_app_a",
        "Software application A",
        "Applicazione software A",
    ),
    field(
        19,
        "software_app_b",
        "Software application B",
        "Applicazione software B",
    ),
    field(
        20,
        "software_app_c",
        "Software application C",
        "Applicazione software C",
    ),
    field(
        21,
        "software_app_d",
        "Software application D",
        "Applicazione software D",
    ),
    field(
        22,
        "software_app_e",
        "Software application E",
        "Applicazione software E",
    ),
    field(24, "location", "Location", "Posizione"),
    field(
        25,
        "location_lat",
        "Location latitude",
        "Latitudine della posizione",
    ),
    field(
        26,
        "location_lon",
        "Location longitude",
        "Longitudine della posizione",
    ),
    field(27, "notes", "Notes", "Note"),
    field(28, "chassis", "Chassis", "Chassis"),
    field(29, "model", "Model", "Modello"),
    field(30, "hw_arch", "HW architecture", "Architettura HW"),
    field(31, "vendor", "Vendor", "Fornitore"),
    field(32, "contract_number", "Contract number", "Numero contratto"),
    field(33, "installer_name", "Installer name", "Nome installatore"),
    field(
        34,
        "deployment_status",
        "Deployment status",
        "Stato di deploy",
    ),
    field(35, "url_a", "URL A", "URL A"),
    field(36, "url_b", "URL B", "URL B"),
    field(37, "url_c", "URL C", "URL C"),
    field(38, "host_networks", "Host networks", "Reti di host"),
    field(
        39,
        "host_netmask",
        "Host subnet mask",
        "Maschera sottorete dell'host",
    ),
    field(40, "host_router", "Host router", "Router dell'host"),
    field(41, "oob_ip", "OOB IP address", "Indirizzo IP OOB"),
    field(
        42,
        "oob_netmask",
        "OOB subnet mask",
        "Maschera sottorete OOB",
    ),
    field(43, "oob_router", "OOB router", "Router OOB"),
    field(
        44,
        "date_hw_purchase",
        "Date HW purchased",
        "Data di acquisto HW",
    ),
    field(
        45,
        "date_hw_install",
        "Date HW installed",
        "Data di installazione HW",
    ),
    field(
        46,
        "date_hw_expiry",
        "Date HW maintenance expires",
        "Data di scadenza manutenzione HW",
    ),
    field(
        47,
        "date_hw_decomm",
        "Date HW decommissioned",
        "Data di dismissione HW",
    ),
    field(48, "site_address_a", "Site address A", "Indirizzo sito A"),
    field(49, "site_address_b", "Site address B", "Indirizzo sito B"),
    field(50, "site_address_c", "Site address C", "Indirizzo sito C"),
    field(51, "site_city", "Site city", "Città sito"),
    field(
        52,
        "site_state",
        "Site state / province",
        "Stato / provincia sito",
    ),
    field(53, "site_country", "Site country", "Nazione sito"),
    field(54, "site_zip", "Site ZIP / postal", "ZIP / Codice postale"),
    field(
        55,
        "site_rack",
        "Site rack location",
        "Posizione del rack nel sito",
    ),
    field(56, "site_notes", "Site notes", "Note sito"),
];

/// Whether an item whose `inventory_link` is `link` fills a field that never leaves the add-on, of
/// those [`FIELDS`] leaves out (a serial number, a MAC address, a person's details) or one it does
/// not know; `0`, or none, fills no field.
pub fn fills_a_field_left_out(link: &str) -> bool {
    match link.trim() {
        "" | "0" => false,
        link => !link
            .parse::<u8>()
            .is_ok_and(|link| FIELDS.iter().any(|field| field.link == link)),
    }
}

/// The fields of [`FIELDS`] that items fill, with their values, in Zabbix's order: of a host
/// whose `inventory_mode` is `mode` and inventory `inventory` (an object, or an empty array when it
/// is off), whose enabled items link to the fields numbered `links`. None unless the inventory is
/// [`AUTOMATIC`]; a field without a value is left out, and a value is trimmed.
pub fn filled_by_items<'a>(
    mode: &str,
    inventory: &'a Value,
    links: &[u8],
) -> Vec<(InventoryField, &'a str)> {
    if mode != AUTOMATIC {
        return vec![];
    }
    FIELDS
        .into_iter()
        .filter(|field| links.contains(&field.link))
        .filter_map(|field| {
            let value = inventory.get(field.name)?.as_str()?.trim();
            (!value.is_empty()).then_some((field, value))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Zabbix 7.0 numbers 70 fields: 8 and 9 are the serial numbers, 12 and 13 the MAC
    /// addresses, 23 the contact person and 57 to 70 the two points of contact.
    #[test]
    fn the_fields_are_zabbix_s_in_its_order_without_serial_numbers_macs_or_people() {
        let links: Vec<u8> = FIELDS.iter().map(|f| f.link).collect();
        let expected: Vec<u8> = (1..=56)
            .filter(|l| ![8, 9, 12, 13, 23].contains(l))
            .collect();
        assert_eq!(links, expected);
        for link in ["", "0", "5", "16", "56"] {
            assert!(!fills_a_field_left_out(link), "{link}");
        }
        for link in ["8", "9", "12", "13", "23", "57", "70", "71", "x"] {
            assert!(fills_a_field_left_out(link), "{link}");
        }
        assert_eq!(FIELDS[4], OS);
        for field in FIELDS {
            assert!(
                !["serialno", "macaddress", "contact", "poc_"]
                    .iter()
                    .any(|left_out| field.name.contains(left_out)),
                "{field:?}"
            );
        }
    }

    /// An inventory as `host.get` answers it: a name typed by hand, the OS and the vendor filled
    /// by items, a field an item links to that holds nothing yet, and fields left out even when
    /// an item fills them.
    #[test]
    fn only_what_items_fill_counts_and_only_with_the_inventory_automatic() {
        let inventory = json!({"name": "OAK-PRINT-03", "contact": "Facilities desk",
                               "os": " Linux 5.10.60 ", "vendor": "Corvid Storage",
                               "model": "", "serialno_a": "Q22B0F8814",
                               "poc_1_name": "Dana Whitfield",
                               "poc_1_email": "dana.whitfield@example.com"});
        let links = [5, 29, 31, 8, 23, 57, 58];
        let filled: Vec<(&str, &str)> = filled_by_items(AUTOMATIC, &inventory, &links)
            .into_iter()
            .map(|(field, value)| (field.name, value))
            .collect();
        assert_eq!(
            filled,
            [("os", "Linux 5.10.60"), ("vendor", "Corvid Storage")]
        );
        for mode in ["0", "-1"] {
            assert!(
                filled_by_items(mode, &inventory, &links).is_empty(),
                "{mode}"
            );
        }
        assert!(filled_by_items(AUTOMATIC, &json!([]), &links).is_empty());
    }
}
