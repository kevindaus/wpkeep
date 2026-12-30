import { useCallback, useEffect, useState } from "react";

import { updateCheck, updateInstall } from "./core";
import type { UpdateView } from "./generated/UpdateView";
import { ErrorNote } from "./Note";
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
      <div className="grid gap-1.5">
        <button className="nav-item" disabled={checking.busy} onClick={check}>
          Check for updates
        </button>
        {asked && <p role="status" className="px-2.5">You have the newest version.</p>}
        {checking.error && <ErrorNote>{checking.error}</ErrorNote>}
      </div>
    );
  }

  return (
    <section className="section bg-card" aria-label="Update">
      <h2 className="heading">WPKeep {update.version} is available</h2>
      {update.notes && <p className="notes meta">{update.notes}</p>}
      <p>WPKeep finishes what it is doing, then restarts. Your sites and passwords stay.</p>
      <button className="btn btn-primary" disabled={installing.busy} onClick={() => installing.run(updateInstall)}>
        {installing.busy ? "Updating…" : "Update and restart"}
      </button>
      {installing.error && <ErrorNote>{installing.error}</ErrorNote>}
    </section>
  );
}
