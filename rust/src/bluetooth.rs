//! Bluetooth adapter and device management through BlueZ's `bluetoothctl`.
//!
//! `bluetoothctl` exits with status 0 even when an operation fails, so every
//! change is confirmed by reading the adapter or device state back.

use crate::actions::{ActionRequest, Plan, ERR_UNKNOWN_ACTION};
use crate::exec::{command, Cancel, JobCtx, Step};
use crate::http::{respond, Resp};
use crate::util::{available, choice};
use serde::Serialize;
use serde_json::json;
use std::time::Duration;

const CTL: &str = "bluetoothctl";
/// `bluetoothctl` waits forever when bluetoothd is down; reads must not stall the page.
const READ_LIMIT: Duration = Duration::from_secs(4);
/// Nearby devices found by a scan can number in the dozens; each costs one `info` call.
const MAX_DEVICES: usize = 32;
const SCAN_SECONDS: &str = "12";
const AUDIO_SINK_UUID: &str = "0000110b-";

#[derive(Serialize, Debug, Default, PartialEq)]
pub struct Adapter {
    pub address: String,
    pub name: String,
    pub powered: bool,
    pub discoverable: bool,
    pub discovering: bool,
}

#[derive(Serialize, Debug, Default, PartialEq)]
pub struct Device {
    pub address: String,
    pub name: String,
    pub icon: String,
    pub paired: bool,
    pub trusted: bool,
    pub connected: bool,
    pub audio: bool,
    pub rssi: Option<i32>,
}

pub fn valid_address(v: &str) -> bool {
    let groups: Vec<&str> = v.split(':').collect();
    groups.len() == 6 && groups.iter().all(|g| g.len() == 2 && g.bytes().all(|c| c.is_ascii_hexdigit()))
}

/// The adapter name is shown to nearby devices. A leading dash would be read as an option.
pub fn valid_alias(v: &str) -> bool {
    !v.is_empty() && v.len() <= 64 && v.trim() == v && !v.starts_with('-') && !v.chars().any(char::is_control)
}

/// The tab indented `Key: value` rows of `bluetoothctl show` and `bluetoothctl info`.
fn properties(text: &str) -> Vec<(&str, &str)> {
    text.lines().filter_map(|line| line.strip_prefix('\t')).filter_map(|row| row.split_once(": ")).map(|(k, v)| (k.trim(), v.trim())).collect()
}

fn value<'a>(rows: &[(&str, &'a str)], key: &str) -> &'a str {
    rows.iter().find(|(k, _)| *k == key).map(|(_, v)| *v).unwrap_or("")
}

/// The address in a `Controller <address> ...` or `Device <address> ...` line.
fn address_of<'a>(line: &'a str, kind: &str) -> Option<&'a str> {
    let mut words = line.split_whitespace();
    (words.next()? == kind).then(|| words.next()).flatten().filter(|a| valid_address(a))
}

/// `None` when there is no adapter (`No default controller available`).
fn parse_adapter(show: &str) -> Option<Adapter> {
    let address = address_of(show.lines().next()?, "Controller")?;
    let rows = properties(show);
    let on = |key| value(&rows, key) == "yes";
    Some(Adapter { address: address.into(), name: value(&rows, "Alias").into(), powered: on("Powered"), discoverable: on("Discoverable"), discovering: on("Discovering") })
}

/// `None` for an unknown device, which prints `Device <address> not available` and no rows.
fn parse_device(info: &str) -> Option<Device> {
    let address = address_of(info.lines().next()?, "Device")?;
    let rows = properties(info);
    if rows.is_empty() {
        return None;
    }
    let on = |key| value(&rows, key) == "yes";
    let name = [value(&rows, "Alias"), value(&rows, "Name"), address].into_iter().find(|v| !v.is_empty()).unwrap_or(address);
    // Printed as `0xffffffc4 (-60)` by current BlueZ and as `-60` by older releases.
    let rssi = value(&rows, "RSSI");
    let rssi = rssi.rsplit_once('(').map(|(_, dbm)| dbm.trim_end_matches(')')).unwrap_or(rssi).parse().ok();
    Some(Device {
        address: address.into(),
        name: name.into(),
        icon: value(&rows, "Icon").into(),
        paired: on("Paired"),
        trusted: on("Trusted"),
        connected: on("Connected"),
        audio: rows.iter().any(|(k, v)| *k == "UUID" && v.contains(AUDIO_SINK_UUID)),
        rssi,
    })
}

/// Addresses from the `Device <address> <name>` lines of `bluetoothctl devices`.
fn listed(devices: &str) -> Vec<&str> {
    devices.lines().filter_map(|line| address_of(line, "Device")).collect()
}

/// Connected first, then paired, then the strongest signal.
fn sort_devices(devices: &mut [Device]) {
    devices.sort_by(|a, b| (!a.connected, !a.paired, -a.rssi.unwrap_or(i32::MIN + 1), &a.name).cmp(&(!b.connected, !b.paired, -b.rssi.unwrap_or(i32::MIN + 1), &b.name)));
}

async fn read(args: &[&str]) -> (String, Result<(), String>) {
    command(&Cancel::new(), Some(READ_LIMIT), "", CTL, args).await
}

/// `GET /api/bluetooth`: the adapter and every paired or recently discovered device.
pub async fn bluetooth() -> Resp {
    if !available(CTL) {
        return respond(&json!({"available": false, "adapter": null, "devices": [], "error": ""}));
    }
    let (show, result) = read(&["show"]).await;
    let Some(adapter) = parse_adapter(&show) else {
        let error = if result.is_err() { "The Bluetooth service is not responding. Check bluetooth.service." } else { "No Bluetooth adapter was found." };
        return respond(&json!({"available": true, "adapter": null, "devices": [], "error": error}));
    };
    // Paired devices are listed first so the cap never hides them.
    let (paired, all) = (read(&["devices", "Paired"]).await.0, read(&["devices"]).await.0);
    let mut addresses = listed(&paired);
    for address in listed(&all) {
        if !addresses.contains(&address) {
            addresses.push(address);
        }
    }
    let mut devices = Vec::new();
    for address in addresses.into_iter().take(MAX_DEVICES) {
        devices.extend(parse_device(&read(&["info", address]).await.0));
    }
    sort_devices(&mut devices);
    respond(&json!({"available": true, "adapter": adapter, "devices": devices, "error": ""}))
}

/// What must be true after an operation for it to count as done.
#[derive(Debug, PartialEq, Clone)]
enum Expect {
    /// The command printed this text.
    Printed(&'static str),
    /// `bluetoothctl show` reports this property value.
    Adapter(&'static str, String),
    /// `bluetoothctl info <address>` reports this property value.
    Device(String, &'static str, &'static str),
    /// The device is no longer known.
    Removed(String),
}

impl Expect {
    /// The read that shows the current state, if the command output alone does not.
    fn query(&self) -> Option<Vec<&str>> {
        match self {
            Expect::Printed(_) => None,
            Expect::Adapter(..) => Some(vec!["show"]),
            Expect::Device(address, ..) => Some(vec!["info", address]),
            Expect::Removed(_) => Some(vec!["devices"]),
        }
    }

    /// `output` is the command output for `Printed` and the `query` output otherwise.
    fn met(&self, output: &str) -> bool {
        match self {
            Expect::Printed(text) => output.contains(text),
            Expect::Adapter(key, want) => parse_adapter(output).is_some() && value(&properties(output), key) == want,
            Expect::Device(_, key, want) => value(&properties(output), key) == *want,
            Expect::Removed(address) => !listed(output).contains(&address.as_str()),
        }
    }
}

/// One `bluetoothctl` call, its time limit in seconds and the state that proves it worked.
#[derive(Debug, PartialEq)]
struct Operation {
    args: Vec<String>,
    limit: u64,
    expect: Expect,
}

fn operation(args: &[&str], limit: u64, expect: Expect) -> Operation {
    Operation { args: args.iter().map(|a| a.to_string()).collect(), limit, expect }
}

/// Validates a request and turns it into `bluetoothctl` calls.
fn operations(request: &ActionRequest) -> Result<Vec<Operation>, String> {
    let p = |key| request.p(key);
    let address = || match request.param_count() {
        1 if valid_address(p("address")) => Ok(p("address").to_ascii_uppercase()),
        _ => Err("select a valid Bluetooth device address".to_string()),
    };
    let switch = |command: &str, property: &'static str| {
        if request.param_count() != 1 || !choice(p("state"), &["on", "off"]) {
            return Err("state must be on or off".to_string());
        }
        let want = if p("state") == "on" { "yes" } else { "no" };
        Ok(vec![operation(&[command, p("state")], 10, Expect::Adapter(property, want.into()))])
    };
    let device = |command: &str, limit, property, want| address().map(|a| operation(&[command, &a], limit, Expect::Device(a.clone(), property, want)));
    match request.action.as_str() {
        "bluetooth.power" => switch("power", "Powered"),
        "bluetooth.discoverable" => switch("discoverable", "Discoverable"),
        "bluetooth.alias" => {
            if request.param_count() != 1 || !valid_alias(p("name")) {
                return Err("the name must be 1\u{2013}64 bytes and must not start with a dash".into());
            }
            Ok(vec![operation(&["system-alias", p("name")], 10, Expect::Adapter("Alias", p("name").into()))])
        }
        "bluetooth.scan" => {
            if request.param_count() != 0 {
                return Err("a scan takes no parameters".into());
            }
            Ok(vec![operation(&["--timeout", SCAN_SECONDS, "scan", "on"], 20, Expect::Printed("Discovery started"))])
        }
        // A paired device is also trusted, so that it can reconnect on its own, and then connected.
        "bluetooth.pair" => Ok(vec![device("pair", 40, "Paired", "yes")?, device("trust", 10, "Trusted", "yes")?, device("connect", 30, "Connected", "yes")?]),
        "bluetooth.connect" => Ok(vec![device("connect", 30, "Connected", "yes")?]),
        "bluetooth.disconnect" => Ok(vec![device("disconnect", 15, "Connected", "no")?]),
        "bluetooth.trust" => Ok(vec![device("trust", 10, "Trusted", "yes")?]),
        "bluetooth.untrust" => Ok(vec![device("untrust", 10, "Trusted", "no")?]),
        "bluetooth.remove" => address().map(|a| vec![operation(&["remove", &a], 15, Expect::Removed(a.clone()))]),
        _ => Err(ERR_UNKNOWN_ACTION.into()),
    }
}

/// Runs one operation and fails unless the expected state is reached.
async fn perform(ctx: JobCtx, op: Operation) -> Result<(), String> {
    let args: Vec<&str> = op.args.iter().map(String::as_str).collect();
    let (output, result) = command(&ctx.cancel, Some(Duration::from_secs(op.limit)), "", CTL, &args).await;
    ctx.out.write_str(&output);
    if ctx.cancel.is_cancelled() {
        return result;
    }
    let reached = match op.expect.query() {
        None => op.expect.met(&output),
        Some(query) => {
            // The daemon can report a new state a moment after the command returns.
            let mut reached = false;
            for attempt in 0..3 {
                if attempt > 0 {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                reached = op.expect.met(&read(&query).await.0);
                if reached {
                    break;
                }
            }
            reached
        }
    };
    if reached {
        return Ok(());
    }
    let reason = match result {
        Err(e) => e,
        Ok(()) => output.lines().rev().map(str::trim).find(|line| !line.is_empty()).unwrap_or("no change was reported").to_string(),
    };
    Err(format!("bluetoothctl {} did not succeed: {reason}", op.args.join(" ")))
}

pub fn bluetooth_action(request: &ActionRequest) -> Plan {
    Ok(operations(request)?
        .into_iter()
        .map(|op| Step::func(&format!("bluetoothctl {}", op.args.join(" ")), move |ctx| perform(ctx, op)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDRESS: &str = "CB:5F:38:D6:FA:DD";
    // Captured from bluetoothctl 5.82 on a UZ801.
    const SHOW: &str = "Controller 02:00:2B:73:4E:4C (public)\n\tManufacturer: 0x001d (29)\n\tName: openstick-debian\n\tAlias: Kitchen stick\n\tPowered: yes\n\tPowerState: on\n\tDiscoverable: no\n\tDiscoverableTimeout: 0x000000b4 (180)\n\tPairable: no\n\tUUID: Audio Source              (0000110a-0000-1000-8000-00805f9b34fb)\n\tDiscovering: yes\n\tRoles: central\nAdvertising Features:\n\tActiveInstances: 0x00 (0)\n";
    const INFO: &str = "Device CB:5F:38:D6:FA:DD (public)\n\tName: Aavante Bar 610\n\tAlias: Aavante Bar 610\n\tClass: 0x00240404 (2360324)\n\tIcon: audio-headset\n\tPaired: yes\n\tBonded: no\n\tTrusted: yes\n\tBlocked: no\n\tConnected: yes\n\tLegacyPairing: no\n\tUUID: Audio Sink                (0000110b-0000-1000-8000-00805f9b34fb)\n\tUUID: Handsfree                 (0000111e-0000-1000-8000-00805f9b34fb)\n\tManufacturerData.Key: 0xffff (65535)\n\tManufacturerData.Value:\n  cf 55 24 2b 86 4d 9c c4                          .U$+.M..        \n\tRSSI: 0xffffffc4 (-60)\n";

    fn request(action: &str, params: &[(&str, &str)]) -> ActionRequest {
        ActionRequest::new(action, params)
    }

    #[test]
    fn adapter_state() {
        let adapter = parse_adapter(SHOW).unwrap();
        assert_eq!(adapter, Adapter { address: "02:00:2B:73:4E:4C".into(), name: "Kitchen stick".into(), powered: true, discoverable: false, discovering: true });
        assert!(parse_adapter("No default controller available\n").is_none());
        assert!(parse_adapter("").is_none());
    }

    #[test]
    fn device_state() {
        let device = parse_device(INFO).unwrap();
        assert_eq!(device, Device { address: ADDRESS.into(), name: "Aavante Bar 610".into(), icon: "audio-headset".into(), paired: true, trusted: true, connected: true, audio: true, rssi: Some(-60) });
        let unnamed = parse_device("Device 11:22:33:44:55:66 (random)\n\tPaired: no\n\tRSSI: -71\n").unwrap();
        assert_eq!((unnamed.name.as_str(), unnamed.rssi, unnamed.audio), ("11:22:33:44:55:66", Some(-71), false));
        assert!(parse_device("Device 00:11:22:33:44:55 not available\n").is_none(), "an unknown device must not be listed");
    }

    #[test]
    fn device_list_and_order() {
        assert_eq!(listed("Device CB:5F:38:D6:FA:DD Aavante Bar 610\n[CHG] noise\nDevice bad name\nDevice 11:22:33:44:55:66 11-22-33-44-55-66\n"), vec![ADDRESS, "11:22:33:44:55:66"]);
        let device = |name: &str, connected, paired, rssi| Device { name: name.into(), connected, paired, rssi, ..Default::default() };
        let mut devices = vec![device("far", false, false, Some(-90)), device("silent", false, false, None), device("paired", false, true, None), device("near", false, false, Some(-40)), device("connected", true, true, None)];
        sort_devices(&mut devices);
        assert_eq!(devices.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["connected", "paired", "near", "far", "silent"]);
    }

    #[test]
    fn request_validation() {
        let rejected = [
            request("bluetooth.connect", &[]),
            request("bluetooth.connect", &[("address", "CB:5F:38:D6:FA")]),
            request("bluetooth.connect", &[("address", "CB:5F:38:D6:FA:DD; reboot")]),
            request("bluetooth.remove", &[("address", "--help")]),
            request("bluetooth.pair", &[("address", ADDRESS), ("extra", "1")]),
            request("bluetooth.power", &[("state", "toggle")]),
            request("bluetooth.discoverable", &[]),
            request("bluetooth.alias", &[("name", "")]),
            request("bluetooth.alias", &[("name", "--timeout")]),
            request("bluetooth.alias", &[("name", "two\nlines")]),
            request("bluetooth.alias", &[("name", " padded ")]),
            request("bluetooth.scan", &[("timeout", "900")]),
            request("bluetooth.block", &[("address", ADDRESS)]),
        ];
        for bad in rejected {
            assert!(operations(&bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn operations_and_expected_state() {
        let pair = operations(&request("bluetooth.pair", &[("address", "cb:5f:38:d6:fa:dd")])).unwrap();
        assert_eq!(pair.iter().map(|op| op.args.join(" ")).collect::<Vec<_>>(), [format!("pair {ADDRESS}"), format!("trust {ADDRESS}"), format!("connect {ADDRESS}")], "the address is upper case");
        assert_eq!(pair[2].expect, Expect::Device(ADDRESS.into(), "Connected", "yes"));
        let off = operations(&request("bluetooth.power", &[("state", "off")])).unwrap();
        assert_eq!(off, vec![operation(&["power", "off"], 10, Expect::Adapter("Powered", "no".into()))]);
        let alias = operations(&request("bluetooth.alias", &[("name", "Kitchen stick")])).unwrap();
        assert_eq!(alias[0].args, ["system-alias", "Kitchen stick"], "the name stays one argument");
        assert_eq!(bluetooth_action(&request("bluetooth.pair", &[("address", ADDRESS)])).unwrap().len(), 3);
    }

    #[test]
    fn success_is_read_from_state_not_exit_status() {
        let connected = Expect::Device(ADDRESS.into(), "Connected", "yes");
        assert_eq!(connected.query(), Some(vec!["info", ADDRESS]));
        assert!(connected.met(INFO));
        assert!(!connected.met(&INFO.replace("Connected: yes", "Connected: no")));
        assert!(!connected.met("Device CB:5F:38:D6:FA:DD not available\n"));
        assert!(Expect::Adapter("Alias", "Kitchen stick".into()).met(SHOW));
        assert!(!Expect::Adapter("Powered", "no".into()).met(SHOW));
        assert!(!Expect::Adapter("Powered", "no".into()).met("No default controller available\n"));
        let removed = Expect::Removed(ADDRESS.into());
        assert!(removed.met("") && !removed.met("Device CB:5F:38:D6:FA:DD Aavante Bar 610\n"));
        let scan = Expect::Printed("Discovery started");
        assert!(scan.query().is_none() && scan.met("Discovery started\n[NEW] Device ...") && !scan.met("Failed to start discovery: org.bluez.Error.NotReady\n"));
    }
}
