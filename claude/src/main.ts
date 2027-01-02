import { serveStdio } from "@modelcontextprotocol/server/stdio";

import { server, usualAddress } from "./relay";

// Another address is only for tests.
const address = process.argv[2] ?? usualAddress();
serveStdio(() => server(address));
