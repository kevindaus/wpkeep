import type { UptimeView } from "./generated/UptimeView";
import { Icon } from "./Icon";
import { ErrorNote } from "./Note";

/** Only the time if it was today. */
function moment(iso: string): string {
  const at = new Date(iso);
  return at.toDateString() === new Date().toDateString()
    ? at.toLocaleTimeString(undefined, { timeStyle: "short" })
    : at.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

/** Whether visitors can use the website, and how WPKeep knows. */
export function Uptime({ uptime }: { uptime: UptimeView }) {
  const { state, problem, since, checked_at } = uptime;
  const checked = `Checked at ${moment(checked_at)}.`;
  if (state === "down") {
    return (
      <ErrorNote>
        The website has been down since {moment(since)}. {problem}{" "}
        <span className="block">{checked}</span>
      </ErrorNote>
    );
  }
  return (
    <p className={state === "up" ? "status status-ok" : "status"}>
      <Icon name={state === "up" ? "check" : "alert"} className="icon-sm" />
      {state === "up"
        ? `The website is up. ${checked}`
        : `WPKeep can't tell if the website is up. ${problem} ${checked}`}
    </p>
  );
}
