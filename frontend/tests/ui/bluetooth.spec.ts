import { test, expect, type Page } from "@playwright/test";

const speaker = {
  address: "CB:5F:38:D6:FA:DD",
  name: "Kitchen speaker",
  icon: "audio-card",
  paired: true,
  trusted: true,
  connected: false,
  audio: true,
  rssi: null as number | null,
};
const headphones = {
  ...speaker,
  address: "11:22:33:44:55:66",
  name: "Travel headphones",
  icon: "audio-headphones",
  paired: false,
  trusted: false,
  rssi: -58,
};

async function device(page: Page) {
  const state = {
    available: true,
    adapter: {
      address: "02:00:2B:73:4E:4C",
      name: "openstick",
      powered: true,
      discoverable: false,
      discovering: false,
    },
    devices: [speaker],
    jobs: [] as Record<string, string>[],
    posted: [] as { action: string; params: Record<string, string> }[],
  };
  await page.route("**/api/**", async (route) => {
    const path = new URL(route.request().url()).pathname.slice(5);
    let json: unknown = {};
    if (path === "session")
      json = { authenticated: true, csrf: "test-csrf", username: "user" };
    else if (path === "status")
      json = { system: { hostname: "OpenStick" }, history: [] };
    else if (path === "bluetooth")
      json = {
        available: state.available,
        adapter: state.available ? state.adapter : null,
        devices: state.devices,
        error: "",
      };
    else if (path === "jobs") json = state.jobs;
    else if (path === "action") {
      const body = route.request().postDataJSON();
      expect(route.request().headers()["x-csrf-token"]).toBe("test-csrf");
      state.posted.push({ action: body.action, params: body.params });
      const id = `job-${state.posted.length}`;
      state.jobs.unshift({
        id,
        label: body.action,
        status: "running",
        started: new Date().toISOString(),
        output: "Discovery started\n",
      });
      json = { job: id };
    }
    await route.fulfill({ json });
  });
  return state;
}

test("a paired device connects only after confirmation and sends its address", async ({
  page,
}) => {
  const state = await device(page);
  await page.goto("/#bluetooth");
  const row = page.getByRole("row", { name: /Kitchen speaker/ });
  await expect(row).toContainText("Speaker · CB:5F:38:D6:FA:DD");
  await expect(row).toContainText("Paired");
  await row.getByRole("button", { name: "Connect", exact: true }).click();
  await expect(page.getByRole("dialog")).toContainText(
    "Connect to Kitchen speaker?",
  );
  expect(state.posted).toEqual([]);
  await page
    .getByRole("button", { name: "Confirm change", exact: true })
    .click();
  await expect
    .poll(() => state.posted)
    .toEqual([
      { action: "bluetooth.connect", params: { address: speaker.address } },
    ]);
});

test("a scan runs inline without a confirmation and found devices can be paired", async ({
  page,
}) => {
  const state = await device(page);
  await page.goto("/#bluetooth");
  await page
    .getByRole("button", { name: "Scan for devices", exact: true })
    .click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: "Scanning…", exact: true }),
  ).toBeDisabled();
  await expect(page.getByText("Looking for nearby devices")).toBeVisible();
  expect(state.posted.map((item) => item.action)).toEqual(["bluetooth.scan"]);

  state.devices = [speaker, headphones];
  state.jobs[0] = { ...state.jobs[0], status: "success" };
  const found = page.getByRole("row", { name: /Travel headphones/ });
  await expect(found).toContainText("Not paired");
  await expect(found).toContainText("-58 dBm");
  await expect(page.getByText("Scan complete")).toBeVisible();
  await found.getByRole("button", { name: "Pair", exact: true }).click();
  await expect(page.getByRole("dialog")).toContainText(
    "Devices that ask for a PIN are not supported",
  );
  await page
    .getByRole("button", { name: "Confirm change", exact: true })
    .click();
  await expect
    .poll(() => state.posted.at(-1))
    .toEqual({
      action: "bluetooth.pair",
      params: { address: headphones.address },
    });
});

test("forgetting and renaming use the device address and the trimmed name", async ({
  page,
}) => {
  const state = await device(page);
  await page.goto("/#bluetooth");
  await page
    .getByLabel("More actions for Kitchen speaker", { exact: true })
    .selectOption("bluetooth.remove");
  await expect(page.getByRole("dialog")).toContainText("must be paired again");
  await page
    .getByRole("button", { name: "Confirm change", exact: true })
    .click();
  await expect.poll(() => state.posted.at(-1)?.action).toBe("bluetooth.remove");

  await page.getByRole("button", { name: "Rename", exact: true }).click();
  await page.getByLabel("Bluetooth name", { exact: true }).fill("Desk stick ");
  await page
    .getByRole("dialog")
    .getByRole("button", { name: "Rename", exact: true })
    .click();
  await page
    .getByRole("button", { name: "Confirm change", exact: true })
    .click();
  await expect
    .poll(() => state.posted.at(-1))
    .toEqual({ action: "bluetooth.alias", params: { name: "Desk stick" } });
});

test("a powered-off adapter and a stick without BlueZ explain what to do", async ({
  page,
}) => {
  const state = await device(page);
  state.adapter.powered = false;
  await page.goto("/#bluetooth");
  await expect(page.getByText("Bluetooth is off.")).toBeVisible();
  await expect(
    page.getByRole("button", { name: "Scan for devices", exact: true }),
  ).toBeDisabled();
  await expect(
    page.getByRole("button", { name: "Turn on", exact: true }),
  ).toBeEnabled();

  state.available = false;
  await page.getByRole("button", { name: "Refresh" }).click();
  await expect(
    page.getByText("Bluetooth tools are not installed."),
  ).toBeVisible();
  await expect(page.getByRole("table")).toHaveCount(0);
});
