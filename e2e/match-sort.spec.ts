import { expect, test, type Page } from "@playwright/test";

const heading = (page: Page, name: string) =>
  page.locator('[data-browser-pane="list"][data-browser-side="main"]').getByRole("columnheader", { name: new RegExp(`^${name}`) });

test("Key then Release Date combine against the loaded track, and another click takes one out", async ({ page }) => {
  await page.goto("/");
  const keyed = page.getByTestId("track-scroll").getByRole("row").filter({ has: page.locator('[data-col="key"]', { hasText: /[A-G]/ }) }).first();
  await expect(keyed).toBeVisible();

  // With nothing loaded a second heading is only another sort.
  await heading(page, "Key").click();
  await heading(page, "Release Date").click();
  await expect(page.locator("[role=columnheader][data-match]")).toHaveCount(0);

  const loaded = ((await keyed.locator('[data-col="key"]').textContent()) ?? "").trim();
  await keyed.locator('[data-col="title"]').dblclick();
  await heading(page, "Key").click();
  await expect(heading(page, "Key")).toHaveAttribute("data-match", "1");
  await expect(heading(page, "Release Date")).toHaveAttribute("data-match", "2");
  await expect(heading(page, "Key")).toHaveCSS("background-color", "rgb(19, 115, 235)");
  // Key was clicked last, so the track's own key is first, then every other
  // the Traffic Light lights, then the rest.
  await expect.poll(async () => {
    const shown = await page.getByTestId("track-scroll").locator('[data-col="key"]').evaluateAll((cells) => cells
      .map((cell) => ({ top: cell.getBoundingClientRect().top, key: (cell.textContent ?? "").trim(), lit: cell.matches("[data-lit]") || cell.querySelector("[data-lit]") !== null }))
      .sort((a, b) => a.top - b.top));
    return shown.map(({ key, lit }) => key === loaded ? 0 : lit ? 1 : 2).join("");
  }).toMatch(/^0+1+2+$/);

  await heading(page, "Date Added").click();
  await heading(page, "BPM").click();
  await expect(page.locator('[role=columnheader][data-match]')).toHaveCount(4);

  await heading(page, "Release Date").click();
  await expect(heading(page, "Release Date")).not.toHaveAttribute("data-match");
  await expect(heading(page, "BPM")).toHaveAttribute("data-match", "1");
  await expect(heading(page, "Key")).toHaveAttribute("data-match", "3");
  await heading(page, "Date Added").click();
  await heading(page, "BPM").click();
  await expect(page.locator("[role=columnheader][data-match]")).toHaveCount(0);
  await expect(heading(page, "Key")).toHaveAttribute("data-sorted", "true");
});

test("the matched list follows MASTER from one CDJ to the other by itself", async ({ page }) => {
  await page.route("**/src/main.tsx*", async (route) => {
    const response = await route.fetch();
    await route.fulfill({ response, body: `
      import { getBackend as linkBackend } from "/src/ipc/client.ts";
      const backend = await linkBackend();
      await backend.edits.setTrackField(["100000"], "key", "Am");
      await backend.edits.setTrackField(["100001"], "key", "Ebm");
      const status = await backend.linkStatus();
      const [cdj] = status.players;
      globalThis.masterCdj = 2;
      backend.linkStatus = async () => ({ ...status, players: [[2, "100000", "First"], [3, "100001", "Second"]].map(([number, id, title]) =>
        ({ ...cdj, number, loaded: { id, title, artist: "" }, playing: true, master: globalThis.masterCdj === number })) });
    ` + await response.text() });
  });
  await page.goto("/?writable&link=on");
  await page.getByRole("treeitem").filter({ hasText: /All Tracks/ }).click();
  const top = () => page.getByTestId("track-scroll").locator('[data-col="key"]').evaluateAll((cells) => cells
    .map((cell) => ({ top: cell.getBoundingClientRect().top, key: (cell.textContent ?? "").trim() }))
    .sort((a, b) => a.top - b.top)[0]?.key);

  await heading(page, "Key").click();
  await heading(page, "BPM").click();
  await expect(heading(page, "Key")).toHaveAttribute("title", /First/);
  await expect.poll(top).toBe("Am");
  const marked = page.getByTestId("track-scroll").locator('[role="row"][data-master]');
  await expect(marked).toHaveCount(1);
  await expect(marked.locator('[data-col="key"]')).toHaveText(/^\s*Am\s*$/);
  await expect(marked.locator('[data-col="title"]')).toHaveCSS("color", "rgb(232, 65, 60)");
  await expect(marked.locator('[data-col="artist"]')).toHaveCSS("color", "rgb(232, 65, 60)");
  await expect(marked.locator('[data-col="bpm"]')).not.toHaveCSS("color", "rgb(232, 65, 60)");

  // The app reads the status again on focus; a real one also pushes it.
  await page.evaluate(() => {
    (globalThis as unknown as { masterCdj: number }).masterCdj = 3;
    window.dispatchEvent(new Event("focus"));
  });
  await expect(heading(page, "Key")).toHaveAttribute("title", /Second/);
  await expect.poll(top).toBe("Ebm");
  await expect(marked).toHaveCount(1);
  await expect(marked.locator('[data-col="key"]')).toHaveText(/^\s*Ebm\s*$/);
  await expect(heading(page, "Key")).toHaveAttribute("data-match", "2");
  await expect(heading(page, "BPM")).toHaveAttribute("data-match", "1");
});
