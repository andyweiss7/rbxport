/**
 * The remembered output device, handed to the engine.
 *
 * The choice lives in Preferences › Audio (`outputDevice`); the engine starts
 * on the system default and builds its stream on the first thing played, so
 * the choice is pushed at start, before anything can play, and again on every
 * change. A device that is not there is not an error: the engine opens the
 * default instead, and the stored choice is left alone for the next time it
 * is.
 */
import { useEffect } from "react";

import { getBackend } from "@/ipc/client";

/**
 * LINK MONITOR, handed to the engine the same way: at start and on change.
 * The engine starts with it off, so a choice left on is pushed at launch.
 */
export function useLinkMonitor(on: boolean): void {
  useEffect(() => {
    void (async () => {
      try {
        const backend = await getBackend();
        await backend.setLinkMonitor(on);
      } catch {
        // No engine behind this build; the choice is still remembered.
      }
    })();
  }, [on]);
}

/** The CDJ-3000 Touch Cue relay, handed to the engine the same way. */
export function useTouchRelay(on: boolean): void {
  useEffect(() => {
    void (async () => {
      try {
        const backend = await getBackend();
        await backend.setTouchRelay(on);
      } catch {
        // No engine behind this build; the choice is still remembered.
      }
    })();
  }, [on]);
}

export function useAudioOutput(outputDevice: string | null): void {
  useEffect(() => {
    void (async () => {
      try {
        const backend = await getBackend();
        await backend.setAudioDevice(outputDevice);
      } catch {
        // No engine behind this build; the choice is still remembered.
      }
    })();
  }, [outputDevice]);
}
