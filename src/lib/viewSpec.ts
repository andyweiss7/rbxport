/**
 * The view a tree selection asks the backend for.
 *
 * Held here because there is more than one browser now — the main one and the
 * sub-browser, each with its own selection — and two copies of this would
 * drift the moment a source kind was added.
 */
import type { KeyDisplay, LinkPlayer, MatchColumn, MatchSpec, SortColumn, TreeNode, ViewSpec } from "@/ipc/types";
import { deviceSource } from "./deviceLibrary";
import { explorerPath } from "./explorer";
import type { TrafficLightReach } from "./camelot";
import { relatedCriterionOf } from "./tree";

export interface SortState {
  column: SortColumn;
  descending: boolean;
  /** The Summary header owns this canonical column and direction. */
  summary?: true;
  /** Headings combined against one track; `column` is the plain sort under it. */
  match?: MatchSpec;
}

/** The track a match order goes by. */
export type MatchReference = Omit<MatchSpec, "columns">;

/**
 * The view's own order: a playlist's membership, the collection's rows.
 *
 * `trackNo` is not a column the backend ranks by — it means "leave the rows in
 * the order this view produced them". That is what makes it the third state of
 * the sort cycle, and what a playlist has to open in: sorting a playlist by
 * anything at all destroys the order somebody put it in.
 */
export const NO_SORT: SortState = { column: "trackNo", descending: false };

/** What a view opens with, which is its own order. */
export const DEFAULT_SORT: SortState = NO_SORT;

/** The spec for a selected node, or the whole collection when none is. */
export function specForNode(
  node: TreeNode | null,
  query: string,
  sort: SortState | null,
  /** How the Key column is shown: classic names or Camelot codes. */
  keyDisplay: KeyDisplay = "classic",
  /** Alphabetical key names, or their order around the Camelot wheel. */
  keySort: "alphabetical" | "musical" = keyDisplay === "alphanumeric" ? "musical" : "alphabetical",
  /**
   * The track Related Tracks relates to: the one on the player. None, and
   * the section's criteria open empty, as rekordbox's do with no track
   * loaded.
   */
  relatedTo: string | null = null,
  /** Bumped after an edit to a stick, so a view of its library opens again. */
  deviceRevision = 0,
): ViewSpec {
  const order = sort ?? DEFAULT_SORT;
  // A stick's own library is read from the stick.
  const device = node ? deviceSource(node, deviceRevision) : null;
  return {
    // A playlist, its parent folder, or a history session narrows the view.
    // History folders still have no members of their own; a device row is
    // its settings panel, and what is under it opens through `deviceSource`.
    // The Explorer's folders open as themselves, and its heading as an empty
    // folder: rekordbox shows an Explorer with nothing in it there.
    // An intelligent playlist is asked for as a playlist: the backend knows
    // which of its playlists are rules and answers with what the rule admits.
    source: device ?? (
      node?.kind === "playlist" || node?.kind === "smartPlaylist"
        ? { kind: "playlist", id: node.id }
        : node?.kind === "folder"
          ? { kind: "playlistFolder", id: node.id }
        : node?.kind === "history"
          ? { kind: "history", id: node.id }
          : node?.kind === "directory"
            ? { kind: "folder", path: explorerPath(node.id) ?? "" }
            : node?.kind === "explorer"
              ? { kind: "folder", path: "" }
              : node?.kind === "relatedCriterion" || node?.kind === "related"
                ? { kind: "related", track: relatedTo ?? "", criterion: relatedCriterionOf(node.id) ?? "bpmKey" }
                : node?.kind === "tagList"
                  ? { kind: "tagList" }
                  : { kind: "collection" }),
    // Shown as Camelot codes, the keys sort round the wheel (1A, 1B, 2A, …,
    // 12B) whichever way they are stored: sorting the stored text put 12A
    // before 1A and a key stored as "Am" after every stored "8A".
    sort: order.column === "key" && (keySort === "musical" || keyDisplay === "alphanumeric") ? "keyCamelot" : order.column,
    descending: order.descending,
    query,
    // A stick's list and a folder on disk are not in the index the match
    // order reads, so they keep the plain sort.
    ...(order.match && !device && node?.kind !== "directory" && node?.kind !== "explorer" ? { match: order.match } : {}),
  };
}

const MATCH_COLUMNS: readonly SortColumn[] = ["key", "bpm", "comment", "releaseDate", "dateAdded"];
const isMatchColumn = (column: SortColumn): column is MatchColumn => MATCH_COLUMNS.includes(column);

/**
 * What the match order goes by: with LINK on, the track on the CDJ that is
 * tempo master, or on the one playing when the master holds none of ours;
 * otherwise the track on the deck here.
 */
export function matchReference(players: readonly LinkPlayer[], deck: MatchReference | null, reach: TrafficLightReach): MatchReference | null {
  const holding = players.filter((player) => player.kind === "player" && player.loaded !== null);
  const loaded = (holding.find((player) => player.master) ?? holding.find((player) => player.playing) ?? (deck ? undefined : holding[0]))?.loaded;
  return loaded ? { trackId: loaded.id, title: loaded.title, reach } : deck;
}

/** The track of ours on the CDJ that holds MASTER, if one does. */
export function masterTrack(players: readonly LinkPlayer[]): LinkPlayer["loaded"] {
  return players.find((player) => player.kind === "player" && player.master && player.loaded !== null)?.loaded ?? null;
}

/**
 * The match order moved to the track on the master CDJ, as MASTER passes from
 * one player to the other. The deck here does not move it: a track tried out
 * in the browser would shuffle the list under the pointer, and playing a list
 * through would jump about in it.
 */
export function followMaster(current: SortState, players: readonly LinkPlayer[], reach: TrafficLightReach): SortState {
  const loaded = masterTrack(players);
  if (!current.match || !loaded || loaded.id === current.match.trackId) return current;
  return { ...current, match: { columns: current.match.columns, trackId: loaded.id, title: loaded.title, reach } };
}

/**
 * A click on a heading, with the match order: a second one of Key, BPM and
 * the date headings (Comments among them, which is where the release date is
 * often written) combines with the first against the loaded track, and more
 * join them. The last one clicked counts most, as sorting by one column and
 * then another does. A click on a combined heading takes it out; once
 * nothing is left to combine, the list has the plain sort of what is left.
 */
export function nextMatchSort(current: SortState, column: SortColumn, reference: MatchReference | null): SortState {
  if (!isMatchColumn(column)) return nextSort(current, column);
  const before = current.match?.columns
    ?? (!current.summary && isMatchColumn(current.column) && current.column !== column ? [current.column] : []);
  const columns = before.includes(column) ? before.filter((one) => one !== column) : [column, ...before];
  // The track matched so far stands when none is loaded now.
  const against = reference ?? current.match;
  if (against && columns.length > 1 && columns.some((one) => one === "key" || one === "bpm")) {
    return { column: columns[0] ?? column, descending: false, match: { ...against, columns } };
  }
  const left = columns[0];
  // The match order had the newest first, so its dates stay that way round.
  if (current.match && left !== undefined) return { column: left, descending: left !== "key" && left !== "bpm" };
  return nextSort(current, column);
}

/**
 * Clicking a heading cycles ascending, descending, off.
 *
 * "Off" is the view's own order rather than another column's: a playlist that
 * could not be put back the way it was would make sorting it a one-way door.
 */
export function nextSort(current: SortState, column: SortColumn, summary = false): SortState {
  // Out of a match order, the heading clicked starts its plain sort.
  if (current.match) return { column, descending: false, ...(summary ? { summary: true as const } : {}) };
  const owner = summary ? { summary: true as const } : {};
  if (current.column !== column || (current.summary === true) !== summary) return { column, descending: false, ...owner };
  if (!current.descending) return { column, descending: true, ...owner };
  return NO_SORT;
}
