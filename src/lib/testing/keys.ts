/** A keydown as the handlers see it; `target` is what `closest` is asked on. */
export function key(
  init: Partial<Pick<KeyboardEvent, "key" | "code" | "ctrlKey" | "metaKey" | "shiftKey" | "altKey" | "isComposing" | "defaultPrevented">>,
  closest: (selector: string) => boolean = () => false,
): KeyboardEvent {
  const target = { closest: (s: string) => (closest(s) ? {} : null) };
  return {
    key: "",
    code: "",
    ctrlKey: false,
    metaKey: false,
    shiftKey: false,
    altKey: false,
    isComposing: false,
    defaultPrevented: false,
    target,
    ...init,
  } as unknown as KeyboardEvent;
}
