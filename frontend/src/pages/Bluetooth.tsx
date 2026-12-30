import { useState } from "react";
import { LoaderCircle, Radar } from "lucide-react";
import { useData } from "../api";
import { JobStatus, useOperation } from "../jobs";
import {
  Badge,
  Card,
  Empty,
  ErrorBox,
  Form,
  Input,
  KV,
  Loading,
  Modal,
  Notice,
  PageIntro,
  Refresh,
  useActions,
} from "../components";

interface Adapter {
  address: string;
  name: string;
  powered: boolean;
  discoverable: boolean;
  discovering: boolean;
}
interface Device {
  address: string;
  name: string;
  icon: string;
  paired: boolean;
  trusted: boolean;
  connected: boolean;
  audio: boolean;
  rssi: number | null;
}
interface BluetoothData {
  available: boolean;
  adapter: Adapter | null;
  devices: Device[];
  error: string;
}

// BlueZ reports freedesktop icon names; show the common ones in plain words.
const kinds: Record<string, string> = {
  "audio-card": "Speaker",
  "audio-headphones": "Headphones",
  "audio-headset": "Headset",
  computer: "Computer",
  "input-gaming": "Controller",
  "input-keyboard": "Keyboard",
  "input-mouse": "Mouse",
  phone: "Phone",
};
const kind = (device: Device) =>
  kinds[device.icon] || (device.audio ? "Audio" : "");

export default function Bluetooth() {
  const { data, error, reload } = useData<BluetoothData>("bluetooth", 4000);
  const { act } = useActions();
  const scan = useOperation("bluetooth.scan");
  const [renaming, setRenaming] = useState(false),
    [name, setName] = useState("");
  const adapter = data?.adapter;
  const forDevice = (device: Device) => ({ address: device.address });
  return (
    <>
      <PageIntro
        title="Bluetooth"
        description="Pair and connect speakers, headphones and other devices."
      >
        <Refresh onClick={reload} />
      </PageIntro>
      <ErrorBox error={error || data?.error} />
      {!data ? (
        <Loading />
      ) : !data.available ? (
        <Notice>
          Bluetooth tools are not installed. Install the <code>bluez</code>{" "}
          package on the Packages page, then reload.
        </Notice>
      ) : (
        adapter && (
          <>
            <Card
              title="Adapter"
              subtitle={adapter.address}
              actions={
                <div className="inline-actions wrap">
                  <button
                    onClick={() => {
                      setName(adapter.name);
                      setRenaming(true);
                    }}
                  >
                    Rename
                  </button>
                  <button
                    disabled={!adapter.powered}
                    onClick={() =>
                      act(
                        "bluetooth.discoverable",
                        { state: adapter.discoverable ? "off" : "on" },
                        adapter.discoverable
                          ? "Stop showing this stick to nearby devices?"
                          : "Show this stick to nearby devices so they can pair with it? BlueZ hides it again after its discoverable timeout (3 minutes by default).",
                        reload,
                      )
                    }
                  >
                    {adapter.discoverable ? "Hide" : "Make discoverable"}
                  </button>
                  <button
                    onClick={() =>
                      act(
                        "bluetooth.power",
                        { state: adapter.powered ? "off" : "on" },
                        adapter.powered
                          ? "Turn Bluetooth off? Connected devices are disconnected."
                          : "Turn Bluetooth on?",
                        reload,
                      )
                    }
                  >
                    {adapter.powered ? "Turn off" : "Turn on"}
                  </button>
                </div>
              }
            >
              <KV
                rows={[
                  ["Name", adapter.name],
                  [
                    "Power",
                    <Badge tone={adapter.powered ? "green" : "neutral"}>
                      {adapter.powered ? "On" : "Off"}
                    </Badge>,
                  ],
                  [
                    "Visibility",
                    <Badge tone={adapter.discoverable ? "amber" : "neutral"}>
                      {adapter.discoverable ? "Discoverable" : "Hidden"}
                    </Badge>,
                  ],
                ]}
              />
            </Card>
            <Card
              title="Devices"
              subtitle="Paired devices and devices found by the last scan"
              actions={
                <button
                  disabled={scan.running || !adapter.powered}
                  onClick={() => act("bluetooth.scan")}
                >
                  {scan.running ? (
                    <LoaderCircle size={14} className="spin" />
                  ) : (
                    <Radar size={14} />
                  )}
                  {scan.running ? "Scanning…" : "Scan for devices"}
                </button>
              }
            >
              <ErrorBox error={scan.error} />
              {scan.job && (
                <JobStatus
                  key={scan.job.id}
                  job={scan.job}
                  title={
                    scan.running
                      ? "Looking for nearby devices"
                      : scan.job.status === "success"
                        ? "Scan complete"
                        : "Scan could not complete"
                  }
                  description={
                    scan.running
                      ? "Put the device in pairing mode. Results appear below."
                      : scan.job.status === "success"
                        ? "Unpaired devices stay listed for about 30 seconds."
                        : "Check the output and try again."
                  }
                />
              )}
              {!adapter.powered && (
                <Notice>Bluetooth is off. Turn it on to scan and connect.</Notice>
              )}
              {data.devices.length ? (
                <div className="table-wrap">
                  <table>
                    <thead>
                      <tr>
                        <th>Device</th>
                        <th>State</th>
                        <th>Signal</th>
                        <th>Control</th>
                      </tr>
                    </thead>
                    <tbody>
                      {data.devices.map((device) => (
                        <tr key={device.address}>
                          <td>
                            <strong>{device.name}</strong>
                            <small className="mono">
                              {[kind(device), device.address]
                                .filter(Boolean)
                                .join(" · ")}
                            </small>
                          </td>
                          <td>
                            <Badge
                              tone={device.connected ? "green" : "neutral"}
                            >
                              {device.connected
                                ? "Connected"
                                : device.paired
                                  ? "Paired"
                                  : "Not paired"}
                            </Badge>
                          </td>
                          <td>
                            {device.rssi == null ? "—" : `${device.rssi} dBm`}
                          </td>
                          <td>
                            <div className="inline-actions">
                              {!device.paired ? (
                                <button
                                  disabled={!adapter.powered}
                                  onClick={() =>
                                    act(
                                      "bluetooth.pair",
                                      forDevice(device),
                                      `Pair with ${device.name}? It will also be trusted, so it can reconnect on its own, and connected. Devices that ask for a PIN are not supported here.`,
                                      reload,
                                    )
                                  }
                                >
                                  Pair
                                </button>
                              ) : (
                                <>
                                  <button
                                    disabled={!adapter.powered}
                                    onClick={() =>
                                      act(
                                        device.connected
                                          ? "bluetooth.disconnect"
                                          : "bluetooth.connect",
                                        forDevice(device),
                                        device.connected
                                          ? `Disconnect ${device.name}?`
                                          : `Connect to ${device.name}? It must be switched on and in range.`,
                                        reload,
                                      )
                                    }
                                  >
                                    {device.connected
                                      ? "Disconnect"
                                      : "Connect"}
                                  </button>
                                  <select
                                    aria-label={`More actions for ${device.name}`}
                                    value=""
                                    onChange={(event) => {
                                      const action = event.target.value;
                                      if (action === "bluetooth.remove")
                                        act(
                                          action,
                                          forDevice(device),
                                          `Forget ${device.name}? It must be paired again before it can connect.`,
                                          reload,
                                        );
                                      else if (action)
                                        act(
                                          action,
                                          forDevice(device),
                                          device.trusted
                                            ? `Stop ${device.name} from reconnecting on its own?`
                                            : `Let ${device.name} reconnect on its own?`,
                                          reload,
                                        );
                                    }}
                                  >
                                    <option value="">More…</option>
                                    <option
                                      value={
                                        device.trusted
                                          ? "bluetooth.untrust"
                                          : "bluetooth.trust"
                                      }
                                    >
                                      {device.trusted
                                        ? "Block auto-reconnect"
                                        : "Allow auto-reconnect"}
                                    </option>
                                    <option value="bluetooth.remove">
                                      Forget
                                    </option>
                                  </select>
                                </>
                              )}
                            </div>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              ) : (
                <Empty>
                  {scan.running
                    ? "Searching for devices…"
                    : "No devices yet. Put a device in pairing mode and scan."}
                </Empty>
              )}
            </Card>
          </>
        )
      )}
      {renaming && (
        <Modal title="Rename adapter" onClose={() => setRenaming(false)}>
          <Form
            submit="Rename"
            onSubmit={() => {
              setRenaming(false);
              act(
                "bluetooth.alias",
                { name: name.trim() },
                `Show this stick to Bluetooth devices as "${name.trim()}"?`,
                reload,
              );
            }}
          >
            <Input
              label="Bluetooth name"
              hint="The name other devices see when this stick is discoverable."
              value={name}
              required
              maxLength={64}
              pattern="[^\-\s].*"
              autoComplete="off"
              onChange={(event) => setName(event.target.value)}
            />
          </Form>
        </Modal>
      )}
    </>
  );
}
