// 选中标记：只有一个，随选中项滑动。选项以 data-slide 标出，标记为容器之内的一个绝对定位的元素。
import { useLayoutEffect, useRef } from "react";

const find = (home: HTMLElement, name: string) => [...home.querySelectorAll<HTMLElement>("[data-slide]")].find((item) => item.dataset.slide === name) ?? null;

/** chosen 为空或不在其中时隐去；watch 为影响位置的其他内容，如字号。首次出现时不滑动 */
export function useSlide<B extends HTMLElement, M extends HTMLElement>(chosen: string | null, ...watch: unknown[]) {
  const box = useRef<B>(null), mark = useRef<M>(null), last = useRef("");
  useLayoutEffect(() => {
    const home = box.current, node = mark.current;
    if (!home || !node) return;
    const item = chosen === null ? null : find(home, chosen);
    const place = (slides: boolean) => {
      if (!item) { node.style.opacity = "0"; last.current = ""; return; }
      let x = 0, y = 0;
      for (let at: HTMLElement | null = item; at && at !== home; at = at.offsetParent as HTMLElement | null) { x += at.offsetLeft; y += at.offsetTop; }
      const next = [x, y, item.offsetWidth, item.offsetHeight].join();
      if (next === last.current) return;
      const still = !slides || !last.current;
      last.current = next;
      if (still) node.style.transition = "none";
      Object.assign(node.style, { opacity: "1", width: `${item.offsetWidth}px`, height: `${item.offsetHeight}px`, transform: `translate(${x}px, ${y}px)` });
      if (still) { void node.offsetWidth; node.style.transition = ""; }
    };
    place(true);
    if (typeof ResizeObserver === "undefined") return;
    // 容器或选项的大小改变时随即重新摆放，不滑动，因此窗口缩放时标记与选项同步
    const observer = new ResizeObserver(() => place(false));
    observer.observe(home);
    if (item) observer.observe(item);
    return () => observer.disconnect();
  }, [chosen, ...watch]);
  return { box, mark };
}
