import { useEffect, useState } from "react";

import { appInfo } from "./core";
import type { AppInfo } from "./generated/AppInfo";

export function App() {
  const [info, setInfo] = useState<AppInfo>();
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    appInfo().then(setInfo, () => setFailed(true));
  }, []);

  return (
    <main>
      <h1>WPKeep</h1>
      {failed && <p role="alert">WPKeep couldn't start. Quit and open it again.</p>}
      {info && <p>Version {info.version}</p>}
    </main>
  );
}
