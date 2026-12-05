/**
 * A Web App page's address names the Computer the page uses (ADR-0082), so reloading a
 * tab keeps it on that Computer whatever another tab of the same browser chose since.
 * The server reads the name when it serves the page; the page writes it into every
 * address it moves to.
 */
export const COMPUTER_PARAMETER = "computer";

/** The parameter's value for the Web App's own computer; a paired computer is named by its id. */
export const OWN_COMPUTER = "local";

/**
 * `route`, a path with its query, naming `computer`, or the Web App's own computer when
 * undefined. The name always goes last, so two addresses for one place compare equal.
 */
export function addressOn(route, computer) {
  const url = new URL(route, "http://page.invalid");
  url.searchParams.delete(COMPUTER_PARAMETER);
  url.searchParams.append(COMPUTER_PARAMETER, computer ?? OWN_COMPUTER);
  return `${url.pathname}${url.search}${url.hash}`;
}
