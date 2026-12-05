/** A thumb still on the screen must not answer the card that has just come under it. */
const SETTLE_MS = 700;
/** The last answer to any waiting request, so a double tap can't answer an Allow card and then the Question below it. */
let answeredAt = -Infinity;

/** True when a tap on a card shown at `shownAt` can be an answer. */
export function settled(shownAt: number) {
  const now = performance.now();
  return now - shownAt >= SETTLE_MS && now - answeredAt >= SETTLE_MS;
}

/** Records that a request was just answered. */
export function markAnswered() {
  answeredAt = performance.now();
}
