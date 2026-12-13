import { useLayoutEffect, useRef, useState } from "react";

export type ReadingPosition = { follow: boolean; anchor?: string | number; offset: number };

export function useReadingPosition(position: ReadingPosition) {
  const feed = useRef<HTMLDivElement>(null);
  const [above, setAbove] = useState(!position.follow);

  function remember() {
    const area = feed.current;
    if (!area?.clientHeight) return;
    position.follow = area.scrollHeight - area.scrollTop - area.clientHeight < 48;
    setAbove(!position.follow);
    if (position.follow) return;
    const top = area.getBoundingClientRect().top;
    for (const [index, item] of area.querySelectorAll<HTMLElement>("[data-message]").entries()) {
      const bounds = item.getBoundingClientRect();
      if (bounds.bottom > top) {
        position.anchor = item.dataset.message?.startsWith("-") ? index : item.dataset.message;
        position.offset = bounds.top - top;
        return;
      }
    }
  }
  function restore() {
    const area = feed.current;
    if (!area?.clientHeight) return;
    if (position.follow) {
      area.scrollTop = area.scrollHeight;
      return;
    }
    if (position.anchor == null) return;
    const item = typeof position.anchor === "number"
      ? area.querySelectorAll<HTMLElement>("[data-message]")[position.anchor]
      : area.querySelector<HTMLElement>('[data-message="' + position.anchor + '"]');
    if (item && !item.dataset.message?.startsWith("-")) position.anchor = item.dataset.message;
    if (item) area.scrollTop += item.getBoundingClientRect().top - area.getBoundingClientRect().top - position.offset;
  }
  useLayoutEffect(restore);
  useLayoutEffect(() => {
    const area = feed.current!;
    const observer = new ResizeObserver(restore);
    observer.observe(area);
    observer.observe(area.querySelector(".messages")!);
    return () => observer.disconnect();
  }, [position]);

  function latest() {
    position.follow = true;
    setAbove(false);
    restore();
  }
  return { feed, above, latest, remember };
}
