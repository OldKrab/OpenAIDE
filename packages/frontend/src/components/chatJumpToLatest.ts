import { useCallback, useState } from "react";

const SHOW_JUMP_TO_LATEST_DISTANCE_PX = 96;
const HIDE_JUMP_TO_LATEST_DISTANCE_PX = 48;

/**
 * Owns whether the Jump to latest control shows, with hysteresis so it does not
 * flicker near its threshold. The caller reports every change that can move the
 * reading position or the end of the Chat.
 */
export function useChatJumpToLatest() {
  const [showJumpToLatest, setShowJumpToLatest] = useState(false);
  const [moreBelow, setMoreBelow] = useState(false);

  const updateJumpToLatest = useCallback((virtualizer: { getDistanceFromEnd: () => number }) => {
    const distanceFromBottom = virtualizer.getDistanceFromEnd();
    setMoreBelow(distanceFromBottom > 2);
    setShowJumpToLatest((visible) => (
      visible
        ? distanceFromBottom > HIDE_JUMP_TO_LATEST_DISTANCE_PX
        : distanceFromBottom > SHOW_JUMP_TO_LATEST_DISTANCE_PX
    ));
  }, []);
  const hideJumpToLatest = useCallback(() => setShowJumpToLatest(false), []);

  return { hideJumpToLatest, moreBelow, showJumpToLatest, updateJumpToLatest };
}
