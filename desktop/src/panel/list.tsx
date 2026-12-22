/** 面板中随内容伸缩的列表：不超过设置的最大高度，也不使面板超出屏幕，但至少留出 120。需要滚动时可用 Tab 到达，以方向键滚动。 */
import { useLayoutEffect, useRef, useState, type ReactNode } from "react";

export function List({ children, label }: { children: ReactNode; label: string }) {
  const inner = useRef<HTMLDivElement>(null), [tall, setTall] = useState(true), [scrolls, setScrolls] = useState(false);
  useLayoutEffect(() => {
    const node = inner.current, box = node?.parentElement;
    if (!node || !box) return;
    const check = () => {
      setTall(node.offsetHeight >= 120);
      setScrolls(box.scrollHeight > box.clientHeight + 1);
      // 占宽度的滚动条画在卡片的右缘之内，不使各列偏离上方的卡片
      node.style.marginRight = `${box.clientWidth - box.offsetWidth}px`;
    };
    check();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(check);
    observer.observe(node);
    observer.observe(box);
    return () => observer.disconnect();
  }, []);
  return <div className="panel-list" data-tall={tall || undefined} role="region" aria-label={label} tabIndex={scrolls ? 0 : undefined}><div ref={inner}>{children}</div></div>;
}
