import { expect, test, type Page } from "@playwright/test";

const heading = (page: Page, name: string) =>
  page.locator('[data-browser-pane="list"][data-browser-side="main"]').getByRole("columnheader", { name: new RegExp(`^${name}`) });

test("Key then Release Date combine against the loaded track, and another click lets go", async ({ page }) => {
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
  await expect(heading(page, "Key")).toHaveAttribute("data-match", "on");
  await expect(heading(page, "Release Date")).toHaveAttribute("data-match", "on");
  await expect(heading(page, "Key")).toHaveCSS("background-color", "rgb(19, 115, 235)");
  // The track's own key first, then every other key the Traffic Light lights,
  // then the rest.
  await expect.poll(async () => {
    const shown = await page.getByTestId("track-scroll").locator('[data-col="key"]').evaluateAll((cells) => cells
      .map((cell) => ({ top: cell.getBoundingClientRect().top, key: (cell.textContent ?? "").trim(), lit: cell.matches("[data-lit]") || cell.querySelector("[data-lit]") !== null }))
      .sort((a, b) => a.top - b.top));
    return shown.map(({ key, lit }) => key === loaded ? 0 : lit ? 1 : 2).join("");
  }).toMatch(/^0+1+2+$/);

  await heading(page, "Date Added").click();
  await heading(page, "BPM").click();
  await expect(page.locator('[role=columnheader][data-match="on"]')).toHaveCount(4);

  await heading(page, "Key").click();
  await expect(page.locator("[role=columnheader][data-match]")).toHaveCount(0);
  await expect(heading(page, "Key")).toHaveAttribute("data-sorted", "true");
});
