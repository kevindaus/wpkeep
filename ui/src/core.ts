// The only file that talks to the Rust core. Each function matches one command.
import { invoke } from "@tauri-apps/api/core";

import type { AppInfo } from "./generated/AppInfo";

export const appInfo = () => invoke<AppInfo>("app_info");
