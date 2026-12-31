import { useEffect, useState } from "react";

import { hostKeyAccept, hostKeyOffered, identityAccept, identityOffered } from "./core";
import type { HostKeyView } from "./generated/HostKeyView";
import type { OtherSiteView } from "./generated/OtherSiteView";
import type { ProfileView } from "./generated/ProfileView";
import { ErrorNote } from "./Note";
import { useAction } from "./useAction";

/** Reads what waits for the user's decision, again after each new attempt. */
function useOffer<T>(profile: ProfileView, read: (profile: string) => Promise<T | null>) {
  const [offer, setOffer] = useState<T | null>(null);
  const { id, last_checked_at } = profile;
  useEffect(() => {
    let current = true;
    read(id).then(
      (found) => current && setOffer(found),
      () => current && setOffer(null),
    );
    return () => {
      current = false;
    };
  }, [id, last_checked_at, read]);
  return offer;
}

/** Nothing is sent to the server before the user agrees here. */
export function HostKeyCheck({ profile }: { profile: ProfileView }) {
  const key = useOffer<HostKeyView>(profile, hostKeyOffered);
  const { busy, error, run } = useAction();
  if (!key) return <p>Test the connection to see the server's fingerprint.</p>;
  const changed = key.known_fingerprint !== null;

  return (
    <section className="notice" aria-label="Server identity">
      <h3 className="heading">{changed ? "This server's identity has changed" : "Is this the right server?"}</h3>
      {changed ? (
        <p>
          Someone may be posing as {key.server}. It can also mean that the host reinstalled or
          moved the server. Ask the host before you accept the new fingerprint.
        </p>
      ) : (
        <p>
          WPKeep hasn't connected to {key.server} before. Compare this fingerprint with the one
          your host shows, usually on its SSH help page or in its control panel. WPKeep hasn't
          sent your login yet.
        </p>
      )}
      <dl className="facts">
        {changed && (
          <>
            <dt>Accepted before</dt>
            <dd>{key.known_fingerprint}</dd>
          </>
        )}
        <dt>{changed ? "Shown now" : "Fingerprint"}</dt>
        <dd>{key.fingerprint}</dd>
        <dt>Type</dt>
        <dd>{key.algorithm}</dd>
      </dl>
      {error && <ErrorNote>{error}</ErrorNote>}
      <button
        className={changed ? "btn btn-danger" : "btn btn-primary"}
        disabled={busy}
        onClick={() => run(() => hostKeyAccept(profile.id, key.fingerprint))}
      >
        {changed ? "Replace the old fingerprint and connect" : "It matches, connect"}
      </button>
    </section>
  );
}

export function OtherSiteCheck({ profile }: { profile: ProfileView }) {
  const other = useOffer<OtherSiteView>(profile, identityOffered);
  const { busy, error, run } = useAction();
  if (!other) return <p>Test the connection to see which site answers.</p>;
  // Files show the database, and not the address.
  const onlyFiles = other.found_address === "" || other.known_address === "";
  const sameAddress = other.known_address === other.found_address;

  return (
    <section className="notice" aria-label="Site identity">
      <h3 className="heading">This is a different WordPress site than before</h3>
      {onlyFiles ? (
        <p>
          The files in this folder use another database than the site you connected before. It may
          be a copy, such as a staging site.
        </p>
      ) : sameAddress ? (
        <p>
          The address {other.found_address} is the same, but the site uses another database. That
          can happen after a move or when a copy took its place.
        </p>
      ) : (
        <dl className="facts">
          <dt>Before</dt>
          <dd>{other.known_address}</dd>
          <dt>Now</dt>
          <dd>{other.found_address}</dd>
        </dl>
      )}
      <p>If you didn't expect this, check the server and the folder in the connection first.</p>
      {error && <ErrorNote>{error}</ErrorNote>}
      <button
        className="btn btn-danger"
        disabled={busy}
        onClick={() => run(() => identityAccept(profile.id, other.finding))}
      >
        This is the right site
      </button>
    </section>
  );
}
