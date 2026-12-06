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
    /// As Zabbix's English frontend names it.
    pub en: &'static str,
    pub it: &'static str,
}

const fn field(link: u8, name: &'static str, en: &'static str, it: &'static str) -> InventoryField {
    InventoryField { link, name, en, it }
}

/// The OS field, which the asset kind by operating system reads too.
pub const OS: InventoryField = field(5, "os", "OS", "Sistema operativo");

/// The fields of Zabbix 7.0's inventory that the live details show, in its order, which is that of
/// `inventory_link`. Left out are the serial numbers, which the catalog has, and the MAC
/// addresses: as with the MeshCentral add-on, the live details carry neither.
pub const FIELDS: [InventoryField; 66] = [
    field(1, "type", "Type", "Tipo"),
    field(2, "type_full", "Type (Full details)", "Tipo (dettagli)"),
    field(3, "name", "Name", "Nome"),
    field(4, "alias", "Alias", "Alias"),
    OS,
    field(
        6,
        "os_full",
        "OS (Full details)",
        "Sistema operativo (dettagli)",
    ),
    field(7, "os_short", "OS (Short)", "Sistema operativo (breve)"),
    field(10, "tag", "Tag", "Tag"),
    field(11, "asset_tag", "Asset tag", "Etichetta di inventario"),
    field(14, "hardware", "Hardware", "Hardware"),
    field(
        15,
        "hardware_full",
        "Hardware (Full details)",
        "Hardware (dettagli)",
    ),
    field(16, "software", "Software", "Software"),
    field(
        17,
        "software_full",
        "Software (Full details)",
        "Software (dettagli)",
    ),
    field(
        18,
        "software_app_a",
        "Software application A",
        "Applicazione A",
    ),
    field(
        19,
        "software_app_b",
        "Software application B",
        "Applicazione B",
    ),
    field(
        20,
        "software_app_c",
        "Software application C",
        "Applicazione C",
    ),
    field(
        21,
        "software_app_d",
        "Software application D",
        "Applicazione D",
    ),
    field(
        22,
        "software_app_e",
        "Software application E",
        "Applicazione E",
    ),
    field(23, "contact", "Contact", "Contatto"),
    field(24, "location", "Location", "Posizione"),
    field(25, "location_lat", "Location latitude", "Latitudine"),
    field(26, "location_lon", "Location longitude", "Longitudine"),
    field(27, "notes", "Notes", "Note"),
    field(28, "chassis", "Chassis", "Chassis"),
    field(29, "model", "Model", "Modello"),
    field(30, "hw_arch", "HW architecture", "Architettura hardware"),
    field(31, "vendor", "Vendor", "Produttore"),
    field(
        32,
        "contract_number",
        "Contract number",
        "Numero di contratto",
    ),
    field(33, "installer_name", "Installer name", "Installatore"),
    field(
        34,
        "deployment_status",
        "Deployment status",
        "Stato di installazione",
    ),
    field(35, "url_a", "URL A", "URL A"),
    field(36, "url_b", "URL B", "URL B"),
    field(37, "url_c", "URL C", "URL C"),
    field(38, "host_networks", "Host networks", "Reti dell'host"),
    field(
        39,
        "host_netmask",
        "Host subnet mask",
        "Maschera di sottorete dell'host",
    ),
    field(40, "host_router", "Host router", "Router dell'host"),
    field(41, "oob_ip", "OOB IP address", "Indirizzo IP OOB"),
    field(
        42,
        "oob_netmask",
        "OOB subnet mask",
        "Maschera di sottorete OOB",
    ),
    field(43, "oob_router", "OOB router", "Router OOB"),
    field(
        44,
        "date_hw_purchase",
        "Date HW purchased",
        "Data di acquisto dell'hardware",
    ),
    field(
        45,
        "date_hw_install",
        "Date HW installed",
        "Data di installazione dell'hardware",
    ),
    field(
        46,
        "date_hw_expiry",
        "Date HW maintenance expires",
        "Scadenza della manutenzione dell'hardware",
    ),
    field(
        47,
        "date_hw_decomm",
        "Date HW decommissioned",
        "Data di dismissione dell'hardware",
    ),
    field(
        48,
        "site_address_a",
        "Site address A",
        "Indirizzo della sede A",
    ),
    field(
        49,
        "site_address_b",
        "Site address B",
        "Indirizzo della sede B",
    ),
    field(
        50,
        "site_address_c",
        "Site address C",
        "Indirizzo della sede C",
    ),
    field(51, "site_city", "Site city", "Città della sede"),
    field(
        52,
        "site_state",
        "Site state / province",
        "Provincia della sede",
    ),
    field(53, "site_country", "Site country", "Paese della sede"),
    field(54, "site_zip", "Site ZIP / postal", "CAP della sede"),
    field(55, "site_rack", "Site rack location", "Posizione nel rack"),
    field(56, "site_notes", "Site notes", "Note sulla sede"),
    field(
        57,
        "poc_1_name",
        "Primary POC name",
        "Nome del referente principale",
    ),
    field(
        58,
        "poc_1_email",
        "Primary POC email",
        "E-mail del referente principale",
    ),
    field(
        59,
        "poc_1_phone_a",
        "Primary POC phone A",
        "Telefono A del referente principale",
    ),
    field(
        60,
        "poc_1_phone_b",
        "Primary POC phone B",
        "Telefono B del referente principale",
    ),
    field(
        61,
        "poc_1_cell",
        "Primary POC cell",
        "Cellulare del referente principale",
    ),
    field(
        62,
        "poc_1_screen",
        "Primary POC screen name",
        "Nome utente del referente principale",
    ),
    field(
        63,
        "poc_1_notes",
        "Primary POC notes",
        "Note sul referente principale",
    ),
    field(
        64,
        "poc_2_name",
        "Secondary POC name",
        "Nome del referente secondario",
    ),
    field(
        65,
        "poc_2_email",
        "Secondary POC email",
        "E-mail del referente secondario",
    ),
    field(
        66,
        "poc_2_phone_a",
        "Secondary POC phone A",
        "Telefono A del referente secondario",
    ),
    field(
        67,
        "poc_2_phone_b",
        "Secondary POC phone B",
        "Telefono B del referente secondario",
    ),
    field(
        68,
        "poc_2_cell",
        "Secondary POC cell",
        "Cellulare del referente secondario",
    ),
    field(
        69,
        "poc_2_screen",
        "Secondary POC screen name",
        "Nome utente del referente secondario",
    ),
    field(
        70,
        "poc_2_notes",
        "Secondary POC notes",
        "Note sul referente secondario",
    ),
];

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

    #[test]
    fn the_fields_are_zabbix_s_in_its_order_without_serial_numbers_and_mac_addresses() {
        let links: Vec<u8> = FIELDS.iter().map(|f| f.link).collect();
        let expected: Vec<u8> = (1..=70).filter(|l| ![8, 9, 12, 13].contains(l)).collect();
        assert_eq!(links, expected);
        assert_eq!(FIELDS[4], OS);
        for field in FIELDS {
            assert!(
                !field.name.contains("serialno") && !field.name.contains("macaddress"),
                "{field:?}"
            );
        }
    }

    /// An inventory as `host.get` answers it: a name and a contact typed by hand, the OS and the
    /// vendor filled by items, and a field an item links to that holds nothing yet.
    #[test]
    fn only_what_items_fill_counts_and_only_with_the_inventory_automatic() {
        let inventory = json!({"name": "OAK-PRINT-03", "contact": "Facilities desk",
                               "os": " Linux 5.10.60 ", "vendor": "Corvid Storage",
                               "model": "", "serialno_a": "Q22B0F8814"});
        let links = [5, 29, 31, 8];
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
