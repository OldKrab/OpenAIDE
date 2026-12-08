# The Web App Can Use Another Computer

Status: accepted

The Web App could use only the App Server of the machine that serves it. A user with a Web App on one machine and OpenAIDE on another could not reach the second from the first. Now the Web App can use another Computer the way the Desktop App does ([ADR-0063](0063-desktop-can-use-another-computers-app-server.md), [ADR-0070](0070-switching-computers-is-in-place-and-keeps-work-running.md)): it pairs with a Pairing Code ([ADR-0081](0081-pairing-has-one-direction.md)) and switches in place.

## Choice

- **The Web App's server is the client.** The Web App's Node server holds the key pair and the list of paired Computers. They live in a folder that belongs to the Web App, under its state root, and only the owner can read that folder. The App Server's own state stays separate. The browser holds no key.
- **The Rust client is reused.** The Node server runs the gateway from `openaide-remote-client` as a child process. The gateway is a subcommand of the App Server binary that the Web App already ships. It publishes the same endpoint and token shape as a same-machine App Server, so the server's existing proxy to an App Server also carries traffic to a paired Computer.
- **Each tab keeps its Computer.** The Computer in use is chosen in each browser tab, not by the deployment. The server routes each page's requests to the App Server that page uses. When one tab switches, no other tab or browser moves, and reloading a tab keeps it on its Computer. A new tab opens on the Computer its browser chose last.
- **The Web App's own App Server keeps running** while a browser uses another Computer, as on the Desktop.
- **The other Computer sees one Remote Device**, named after the machine that serves the Web App, however many browsers use it.
- **Sharing works as in any App Shell.** A browser adds a device to the Computer it is using with **Give another device access**. To share a different Computer, it switches to that Computer first.

## Mechanism

A page's address names the Computer it uses in a `computer` query parameter: a paired Computer's id, or `local` for the Web App's own. The server opens a page on the Computer its address names, so a reloaded tab stays where it was. An address that names none, such as a new tab's, opens on the browser's choice: a cookie on the Web App's origin that the last switch in any tab sets. The page then writes its Computer into its address and keeps it in every address it moves to. An address naming a Computer no longer paired opens on the Web App's own and leaves the cookie alone.

The page addresses its Computer in all its App Server paths, so it keeps the Computer it opened on when another tab of the same browser switches. The tab that switches loads its current place on the new Computer as a new client, replacing the page as the Desktop App's window does ([ADR-0070](0070-switching-computers-is-in-place-and-keeps-work-running.md)); other tabs stay where they are. The server never forwards the browser's cookies to an App Server.

## Considered Options

- **iroh in the browser through WebAssembly.** Rejected:
  - it can only use relays, never a direct path;
  - the key pair would live in browser storage;
  - every browser would be a separate Remote Device that has to be paired on its own.
- **`@number0/iroh` in the Node server.** Rejected: it would be a fourth implementation of the Pairing Code and the connection, after the App Server, the Rust client, and the Mobile App, which works against the shared core of ADR-0081.
- **Reusing the App Server's key pair as the client key.** Rejected: one key would play two roles, and the client's identity would belong to the App Server's state instead of the App Shell's, unlike the Desktop's key.
- **One Computer choice shared by every browser.** Rejected: one user's switch would move every other open browser to a different Computer under them.
- **Reloading onto the browser's choice.** Rejected: a reloaded tab moved to whichever Computer another tab chose last, so two tabs could not keep two Computers.
- **Keeping each tab's Computer in session storage.** Rejected: the server chooses the Computer before the page's script runs, so a reloaded tab would first open on the browser's choice and then have to switch again.

## Consequences

- The deployment's access control now also protects every Computer the Web App is paired with. Anyone who can reach the Web App can use them. A deployment without a password or an authenticating proxy exposes them too.
- Removing the Web App on the other Computer cuts off every browser of that deployment at once.
- Every history entry's address names its Computer, so going Back across a switch returns the tab to the Computer it used there.
- The gateway child process becomes part of the Web App server's lifecycle. Its start, exit, and restart are logged like the App Server's.
- The Web App provides the Computers capability that the Desktop and Mobile shells already provide. The shared Remote section and the switcher work unchanged.
