import { useCallback, useEffect, useState } from "react";

import { updateCheck, updateInstall } from "./core";
import type { UpdateView } from "./generated/UpdateView";
import { useAction } from "./useAction";

const FOUR_HOURS = 4 * 60 * 60 * 1000;

/** Offers a newer version. Nothing is installed until the user asks. */
export function Updates() {
  const [update, setUpdate] = useState<UpdateView | null>();
  const [asked, setAsked] = useState(false);
  const checking = useAction();
  const installing = useAction();

  // A check that nobody asked for fails silently, for example when offline.
  const checkQuietly = useCallback(() => {
    updateCheck().then(setUpdate, () => {});
  }, []);

  useEffect(() => {
    checkQuietly();
    const timer = setInterval(checkQuietly, FOUR_HOURS);
    return () => clearInterval(timer);
  }, [checkQuietly]);

  async function check() {
    setAsked(await checking.run(async () => setUpdate(await updateCheck())));
  }

  if (!update) {
    return (
      <div className="actions">
        <button className="plain" disabled={checking.busy} onClick={check}>
          Check for updates
        </button>
        {asked && <p role="status">You have the newest version.</p>}
        {checking.error && <p role="alert">{checking.error}</p>}
      </div>
    );
  }

  return (
    <section className="notice" aria-label="Update">
      <h2>WPKeep {update.version} is available</h2>
      {update.notes && <p className="notes">{update.notes}</p>}
      <p>WPKeep finishes what it is doing, then restarts. Your sites and passwords stay.</p>
      <button disabled={installing.busy} onClick={() => installing.run(updateInstall)}>
        {installing.busy ? "Updating…" : "Update and restart"}
      </button>
      {installing.error && <p role="alert">{installing.error}</p>}
    </section>
  );
}
