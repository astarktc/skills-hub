import { useLayoutEffect, useRef, type RefObject } from "react";

/**
 * For a part of a surface that goes away once its control has worked (Settings'
 * "Save N folders", "Try again"): focus inside it is handed to `to` as it is removed.
 *
 * It has to happen **before** the element leaves the page. Once a dialog loses its
 * focused control, its focus manager puts focus on the dialog itself and again on the
 * next frame, over whatever was focused meanwhile; handed over first, focus never left.
 * Focus the operator has placed elsewhere is not touched, nor is anything when `to` goes
 * with it (the pane closing: `to` stands before this part, so it is already gone).
 */
export function useFocusHandover<E extends HTMLElement>(to: RefObject<HTMLElement | null>): RefObject<E | null> {
  const part = useRef<E>(null);
  useLayoutEffect(() => {
    const node = part.current;
    return () => {
      // `to` as it is when this part goes, not as it was when it came.
      // eslint-disable-next-line react-hooks/exhaustive-deps
      if (node?.contains(document.activeElement)) to.current?.focus();
    };
  }, [to]);
  return part;
}
