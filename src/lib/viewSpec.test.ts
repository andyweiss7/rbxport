import { describe, expect, it } from "vitest";

import { DEFAULT_SORT, NO_SORT, followMaster, matchReference, nextMatchSort, nextSort, specForNode } from "./viewSpec";
import type { LinkPlayer, TreeNode } from "@/ipc/types";

const playlist: TreeNode = { id: "pl-1", name: "Warm Up", kind: "playlist", depth: 1 };
const folder: TreeNode = { id: "f-1", name: "SHOWS", kind: "folder", depth: 1 };
const device: TreeNode = { id: "device:/Volumes/X", name: "X", kind: "device", depth: 0 };

describe("specForNode", () => {
  it("narrows to a playlist", () => {
    expect(specForNode(playlist, "", null).source).toEqual({ kind: "playlist", id: "pl-1" });
  });

  it("opens a playlist folder over its descendants", () => {
    expect(specForNode(folder, "", null).source).toEqual({ kind: "playlistFolder", id: "f-1" });
  });

  it("shows the collection for nodes without a track source", () => {
    for (const node of [device, null]) {
      expect(specForNode(node, "", null).source).toEqual({ kind: "collection" });
    }
  });

  it("carries the query and the sort through", () => {
    const spec = specForNode(playlist, "artbat", { column: "bpm", descending: true });
    expect(spec.query).toBe("artbat");
    expect(spec.sort).toBe("bpm");
    expect(spec.descending).toBe(true);
  });

  it("carries DJ Play Count to the backend sort key", () => {
    expect(specForNode(playlist, "", { column: "djPlayCount", descending: true }).sort)
      .toBe("djPlayCount");
  });

  it("carries each detail column to the backend as its own sort key", () => {
    for (const column of ["size", "color", "location", "trackNumber", "fileType", "publishTrackInfo"] as const) {
      expect(specForNode(playlist, "", { column, descending: false }).sort).toBe(column);
    }
  });

  it("falls back to the default order when nothing is chosen", () => {
    const spec = specForNode(playlist, "", null);
    expect(spec.sort).toBe(DEFAULT_SORT.column);
    expect(spec.descending).toBe(DEFAULT_SORT.descending);
  });
});

describe("nextSort", () => {
  it("cycles ascending, descending, off", () => {
    const first = nextSort(DEFAULT_SORT, "bpm");
    expect(first).toEqual({ column: "bpm", descending: false });
    const second = nextSort(first, "bpm");
    expect(second).toEqual({ column: "bpm", descending: true });
    // Off is the view's own order, not another column's: a playlist that could
    // not be put back the way it was would make sorting it a one-way door.
    expect(nextSort(second, "bpm")).toEqual(NO_SORT);
    expect(NO_SORT.column).toBe("trackNo");
  });

  it("opens a view in its own order", () => {
    expect(DEFAULT_SORT).toEqual(NO_SORT);
    expect(specForNode(playlist, "", null).sort).toBe("trackNo");
  });

  it("starts a different column ascending rather than continuing the cycle", () => {
    expect(nextSort({ column: "bpm", descending: true }, "artist")).toEqual({
      column: "artist",
      descending: false,
    });
  });
});

describe("the Explorer's views", () => {
  it("opens a folder as itself", () => {
    const node: TreeNode = { id: "dir:0:/Users/x/Music", name: "Music", kind: "directory", depth: 1, lazy: true };
    expect(specForNode(node, "", null).source).toEqual({ kind: "folder", path: "/Users/x/Music" });
  });

  it("opens the heading as an empty folder, which is what rekordbox shows there", () => {
    const node: TreeNode = { id: "explorer", name: "Explorer", kind: "explorer", depth: 0, expanded: true };
    expect(specForNode(node, "", null).source).toEqual({ kind: "folder", path: "" });
  });
});

describe("the Key column's sort order", () => {
  const node = { id: "all", name: "All Tracks", kind: "allTracks" as const, depth: 0 };
  it("sorts classic names alphabetically, and Camelot codes round the wheel", () => {
    expect(specForNode(node, "", { column: "key", descending: false }, "classic", "alphabetical").sort).toBe("key");
    // 1A, 1B, 2A, … 12B rather than 12A before 1A.
    expect(specForNode(node, "", { column: "key", descending: false }, "alphanumeric", "alphabetical").sort).toBe("keyCamelot");
  });
  it("sorts musically independently of display format", () => {
    expect(specForNode(node, "", { column: "key", descending: true }, "classic", "musical").sort).toBe("keyCamelot");
    expect(specForNode(node, "", { column: "key", descending: true }, "alphanumeric", "musical").sort).toBe("keyCamelot");
  });
  it("only the key column changes with the display", () => {
    expect(specForNode(node, "", { column: "bpm", descending: false }, "alphanumeric", "musical").sort).toBe("bpm");
  });
});

describe("Summary sort ownership", () => {
  it("cycles the same canonical column and transfers ownership ascending", () => {
    const summary = nextSort(NO_SORT, "artist", true);
    expect(summary).toEqual({ column: "artist", descending: false, summary: true });
    expect(nextSort(summary, "artist", true)).toEqual({ column: "artist", descending: true, summary: true });
    expect(nextSort(nextSort(summary, "artist", true), "artist", true)).toEqual(NO_SORT);
    expect(nextSort(summary, "artist")).toEqual({ column: "artist", descending: false });
    expect(nextSort({ column: "artist", descending: true }, "artist", true)).toEqual(summary);
    expect(specForNode(null, "", nextSort(NO_SORT, "key", true), "classic", "musical").sort).toBe("keyCamelot");
  });
});

describe("the match order", () => {
  const one = { trackId: "1", title: "One", reach: "related3" as const };
  const two = { trackId: "2", title: "Two", reach: "related3" as const };
  const byKey = nextMatchSort(NO_SORT, "key", one);
  const cdj = (number: number, id: string | null, on: Partial<LinkPlayer> = {}): LinkPlayer => ({
    number, name: "CDJ-3000", kind: "player", address: "", loaded: id === null ? null : { id, title: `T${id}`, artist: "" },
    playing: false, master: false, sync: false, cued: false, linkCue: false, mounted: true, ...on,
  });

  it("combines headings, the last one clicked counting most", () => {
    expect(byKey).toEqual({ column: "key", descending: false });
    const pair = nextMatchSort(byKey, "bpm", one);
    expect(pair).toEqual({ column: "bpm", descending: false, match: { columns: ["bpm", "key"], ...one } });
    expect(nextMatchSort(pair, "comment", one).match?.columns).toEqual(["comment", "bpm", "key"]);
  });

  it("takes a heading out on another click, and keeps the rest", () => {
    const three = nextMatchSort(nextMatchSort(byKey, "bpm", one), "comment", one);
    const two = nextMatchSort(three, "bpm", one);
    expect(two).toEqual({ column: "comment", descending: false, match: { columns: ["comment", "key"], ...one } });
    expect(nextMatchSort(two, "bpm", one).match?.columns).toEqual(["bpm", "comment", "key"]);
    // One left is that heading's plain sort, a date still newest first.
    expect(nextMatchSort(two, "comment", one)).toEqual({ column: "key", descending: false });
    expect(nextMatchSort(two, "key", one)).toEqual({ column: "comment", descending: true });
    expect(nextMatchSort(nextMatchSort(two, "key", one), "key", one).match?.columns).toEqual(["key", "comment"]);
    expect(nextMatchSort(two, "title", one)).toEqual({ column: "title", descending: false });
  });

  it("goes by the track loaded now, or the one it had when none is", () => {
    const three = nextMatchSort(nextMatchSort(byKey, "bpm", one), "comment", one);
    expect(nextMatchSort(three, "bpm", two).match).toEqual({ columns: ["comment", "key"], ...two });
    expect(nextMatchSort(three, "bpm", null).match).toEqual({ columns: ["comment", "key"], ...one });
  });

  it("takes Comments and Date Added as dates, which need a key or a BPM beside them", () => {
    const byComment = nextMatchSort(NO_SORT, "comment", one);
    expect(nextMatchSort(byComment, "dateAdded", one)).toEqual({ column: "dateAdded", descending: false });
    const three = nextMatchSort(nextMatchSort(byComment, "key", one), "dateAdded", one);
    expect(three.match?.columns).toEqual(["dateAdded", "key", "comment"]);
    expect(nextMatchSort(three, "key", one)).toEqual({ column: "dateAdded", descending: true });
  });

  it("sorts plainly with no track loaded, and beside any other heading", () => {
    expect(nextMatchSort(byKey, "releaseDate", null)).toEqual({ column: "releaseDate", descending: false });
    expect(nextMatchSort({ column: "title", descending: false }, "key", one)).toEqual({ column: "key", descending: false });
  });

  it("reaches the backend for the library's lists, not a stick's or a folder's", () => {
    const pair = nextMatchSort(byKey, "bpm", one);
    expect(specForNode(playlist, "", pair).match).toEqual(pair.match);
    expect(specForNode({ id: "explorer:/x", name: "x", kind: "directory", depth: 1 }, "", pair).match).toBeUndefined();
  });

  it("goes by the master CDJ, then a playing one, then the deck here", () => {
    expect(matchReference([cdj(2, "2", { playing: true }), cdj(3, "3", { master: true })], one, "related3")?.trackId).toBe("3");
    expect(matchReference([cdj(2, "2", { playing: true }), cdj(3, null, { master: true })], one, "related3")?.trackId).toBe("2");
    expect(matchReference([cdj(2, "2")], one, "related3")).toBe(one);
    expect(matchReference([cdj(2, "2")], null, "related3")?.trackId).toBe("2");
    expect(matchReference([], null, "related3")).toBeNull();
  });
  it("follows MASTER from one CDJ to the other, and nothing else", () => {
    const pair = nextMatchSort(byKey, "comment", one);
    const moved = followMaster(pair, [cdj(2, "1"), cdj(3, "2", { master: true })], "related2");
    expect(moved.match).toEqual({ columns: ["comment", "key"], trackId: "2", title: "T2", reach: "related2" });
    // The same track, a master with none of ours, one only playing, no match order.
    expect(followMaster(pair, [cdj(2, "1", { master: true })], "related3")).toBe(pair);
    expect(followMaster(pair, [cdj(2, null, { master: true }), cdj(3, "2", { playing: true })], "related3")).toBe(pair);
    expect(followMaster(byKey, [cdj(3, "2", { master: true })], "related3")).toBe(byKey);
  });
});
