/**
 * @vitest-environment jsdom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createMockBackend } from "../../ipc/backend-mock";
import { __setBackend } from "../../ipc/client";
import { defaultLayout, resolve } from "../../lib/columns";
import { DEFAULT_PREFERENCES, type Preferences } from "../../lib/preferences";
import { PreferencesProvider } from "@/store/usePreferences";
import { TrackTable } from "./TrackTable";

let host: HTMLDivElement;
let root: Root;
const noop = () => {};
const columns = resolve(defaultLayout());
const blocked = vi.fn();
const settle = (ms = 20) => act(async () => { await new Promise((done) => setTimeout(done, ms)); });
const byDoubleClick: Preferences = {
  ...DEFAULT_PREFERENCES,
  advanced: { ...DEFAULT_PREFERENCES.advanced, doubleClickToEdit: true },
};

async function render(locked: boolean, preferences: Preferences = DEFAULT_PREFERENCES, link = locked) {
  act(() => {
    root.render(
      <PreferencesProvider value={{ preferences, update: noop, reset: noop }}>
        <TrackTable
          spec={{ source: { kind: "collection" }, sort: "trackNo", descending: false, query: "" }}
          onSortChange={noop}
          title="List"
          query=""
          onQueryChange={noop}
          columns={columns}
          onColumnMove={noop}
          onColumnResize={noop}
          onColumnToggle={noop}
          onColumnAutoSize={noop}
          onColumnAutoSizeAll={noop}
          libraryGeneration={0}
          onEditField={noop}
          onEditBlocked={locked ? blocked : undefined}
          clicksOnlySelect={link}
        />
      </PreferencesProvider>,
    );
  });
  await settle();
  await settle();
}

const cell = (col: string) => {
  const found = host.querySelector<HTMLElement>(`[role="row"][aria-selected] [data-col="${col}"]`);
  if (!found) throw new Error(`no ${col} cell`);
  return found;
};
const click = async (col: string) => {
  for (const type of ["mousedown", "mouseup", "click"]) {
    act(() => { cell(col).dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, detail: 1 })); });
  }
  await settle(350);
};
const editor = () => host.querySelector('[role="row"][aria-selected] input');

beforeEach(() => {
  globalThis.IS_REACT_ACT_ENVIRONMENT = true;
  Object.defineProperty(HTMLElement.prototype, "offsetHeight", { configurable: true, get: () => 600 });
  Object.defineProperty(HTMLElement.prototype, "offsetWidth", { configurable: true, get: () => 1200 });
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  __setBackend(createMockBackend({ trackCount: 5, latencyMs: 0, writable: true }));
  blocked.mockClear();
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  __setBackend(null);
});

describe("clicking a selected track again", () => {
  it.each(["title", "artist"])("does nothing on its %s while LINK locks edits", async (col) => {
    await render(true);
    await click(col);
    await click(col);
    expect(blocked).not.toHaveBeenCalled();
    expect(editor()).toBeNull();
  });

  it("opens the title when edits are allowed", async () => {
    await render(false);
    await click("title");
    expect(editor()).toBeNull();
    await click("title");
    expect(editor()).not.toBeNull();
  });

  it("still explains any other lock", async () => {
    await render(true, DEFAULT_PREFERENCES, false);
    await click("title");
    await click("title");
    expect(blocked).toHaveBeenCalledOnce();
    expect(editor()).toBeNull();
  });

  it("still explains the lock on a double click meant to edit", async () => {
    await render(true, byDoubleClick);
    act(() => { cell("artist").dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true, button: 0, detail: 2 })); });
    expect(blocked).toHaveBeenCalledOnce();
    expect(editor()).toBeNull();
  });
});
