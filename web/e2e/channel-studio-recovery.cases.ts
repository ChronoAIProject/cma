import { expect, test } from "@playwright/test";
import { chooseStudioPlatform, setup } from "./channel-setup.fixture";
import { channelCapabilities } from "../build/fixtures/eventGateway";

export function registerChannelStudioRecoveryCases() {
  test("LOCAL #6229 keyboard load and refresh retain Lark selector focus", async ({
    page,
    baseURL,
  }) => {
    await setup(page, baseURL!);
    const cdp = await page.context().newCDPSession(page);
    await cdp.send("Emulation.setFocusEmulationEnabled", { enabled: true });
    await page
      .getByLabel("Channel name", { exact: true })
      .fill("Lark focus fixture");
    await page.route("**/v1/channel-capabilities", (route) =>
      route.fulfill({
        json: {
          ...channelCapabilities,
          relay_authoring: {
            ...channelCapabilities.relay_authoring,
            lark_resource_writes_enabled: true,
            platforms: channelCapabilities.relay_authoring.platforms.map(
              (platform) => ({
                ...platform,
                verification_modes: [
                  ...platform.verification_modes,
                  { id: "native_event", writes_enabled: true },
                ],
              }),
            ),
          },
        },
      }),
    );
    await page.reload();
    await expect(page.getByLabel("Channel name", { exact: true })).toHaveValue(
      "Lark focus fixture",
    );

    let release: (() => void) | undefined;
    let reads = 0;
    const connection = {
      user_service_id: "fixture-service",
      catalog_service_id: "fixture-catalog",
      name: "Fixture bot",
      source: "organization",
      platform: "lark",
    };
    await page.route(
      "**/v1/relay-resource-connections?platform=lark",
      async (route) => {
        const attempt = ++reads;
        await new Promise<void>((resolve) => {
          release = resolve;
        });
        if (attempt === 3)
          await route.fulfill({
            status: 503,
            json: { detail: "Fixture refusal" },
          });
        else
          await route.fulfill({
            json: { items: attempt === 1 ? [] : [connection] },
          });
      },
    );
    await chooseStudioPlatform(page, "Lark / Feishu", "Relay");
    await page.getByText("App and resources", { exact: true }).click();
    await page
      .getByRole("checkbox", {
        name: "Read media in rich-text posts",
        exact: true,
      })
      .check();

    const load = page.getByRole("button", {
      name: "Load my bot connections",
      exact: true,
    });
    const refresh = page.getByRole("button", {
      name: "Refresh connections",
      exact: true,
    });
    const retry = page.getByRole("button", {
      name: "Retry connections",
      exact: true,
    });
    await load.focus();
    for (const [next, status] of [
      [refresh, page.getByText("No eligible Lark bot connections were found.")],
      [
        refresh,
        page.getByRole("button", {
          name: "Existing bot API connection",
          exact: true,
        }),
      ],
      [
        retry,
        page.getByText(
          "Connections could not be loaded. Retry or enter the existing IDs manually.",
        ),
      ],
      [
        refresh,
        page.getByRole("button", {
          name: "Existing bot API connection",
          exact: true,
        }),
      ],
    ] as const) {
      const previousReads = reads;
      release = undefined;
      await page.keyboard.press("Enter");
      await expect(load).toBeDisabled();
      await expect(load).toBeFocused();
      await expect.poll(() => Boolean(release)).toBe(true);
      await page.keyboard.press("Enter");
      release!();
      await expect(next).toBeEnabled();
      await expect(status).toBeVisible();
      await expect(next).toBeFocused();
      expect(reads).toBe(previousReads + 1);
    }
  });
}
