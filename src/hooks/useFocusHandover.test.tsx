// The rule in the real DOM order React removes things in: who holds focus the moment the
// part is gone, with no frame in between for a dialog's focus manager to step in.

import { act, cleanup, render, screen } from "@testing-library/react";
import { useRef } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { useFocusHandover } from "./useFocusHandover";

function Part({ to }: { to: React.RefObject<HTMLElement | null> }) {
  const part = useFocusHandover<HTMLDivElement>(to);
  return (
    <div ref={part}>
      <button>Save</button>
    </div>
  );
}

function Surface({ part }: { part: boolean }) {
  const heading = useRef<HTMLHeadingElement>(null);
  return (
    <section>
      <h4 ref={heading} tabIndex={-1}>
        Folders
      </h4>
      {part ? <Part to={heading} /> : null}
      <button>Elsewhere</button>
    </section>
  );
}

afterEach(cleanup);

describe("useFocusHandover", () => {
  it("hands focus over before the part that held it is gone", () => {
    const { rerender, container } = render(<Surface part />);
    const went: (EventTarget | null)[] = [];
    container.addEventListener("focusout", (event) => went.push(event.relatedTarget));
    act(() => screen.getByText("Save").focus());
    rerender(<Surface part={false} />);
    expect(document.activeElement).toBe(screen.getByText("Folders"));
    // Never to nowhere, which is what a dialog takes back.
    expect(went).toEqual([screen.getByText("Folders")]);
  });

  it("leaves focus the operator placed elsewhere", () => {
    const { rerender } = render(<Surface part />);
    act(() => screen.getByText("Elsewhere").focus());
    let left = false;
    screen.getByText("Elsewhere").addEventListener("blur", () => (left = true));
    rerender(<Surface part={false} />);
    expect(left).toBe(false);
    expect(document.activeElement).toBe(screen.getByText("Elsewhere"));
  });

  it("does nothing when the whole surface goes", () => {
    const { rerender } = render(<Surface part />);
    const heading = screen.getByText("Folders");
    let focused = 0;
    heading.addEventListener("focus", () => (focused += 1));
    act(() => screen.getByText("Save").focus());
    rerender(<></>);
    expect(focused).toBe(0);
  });
});
