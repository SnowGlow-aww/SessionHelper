// 界面图标：16 格、线宽 1.3 的线条，依原版所用的 SF Symbols 的样子自行绘制（系统图标不能用于其他系统）。颜色随文字，尺寸以 em 计，随字号变化。
import type { ReactNode } from "react";

const chevron = (d: string) => <path d={d} strokeWidth={1.7} />;
const solid = { fill: "currentColor", stroke: "none" } as const;

const drawings = {
  window: <><rect x={1.6} y={2.8} width={12.8} height={10.4} rx={2.3} /><g {...solid}><circle cx={4} cy={5} r={0.62} /><circle cx={5.9} cy={5} r={0.62} /><circle cx={7.8} cy={5} r={0.62} /></g></>,
  menuBar: <><rect x={1.6} y={2.8} width={12.8} height={10.4} rx={2.3} /><path d="M1.8 5.7h12.4" /></>,
  tray: <><rect x={1.6} y={2.8} width={12.8} height={10.4} rx={2.3} /><path d="M1.8 10.3h12.4M11.6 11.8h.6" /></>,
  gear: <><path d="M7.07 1.57A6.5 6.5 0 0 1 8.93 1.57L9.28 3.01A5.15 5.15 0 0 1 10.62 3.57L11.89 2.8A6.5 6.5 0 0 1 13.2 4.11L12.43 5.38A5.15 5.15 0 0 1 12.99 6.72L14.43 7.07A6.5 6.5 0 0 1 14.43 8.93L12.99 9.28A5.15 5.15 0 0 1 12.43 10.62L13.2 11.89A6.5 6.5 0 0 1 11.89 13.2L10.62 12.43A5.15 5.15 0 0 1 9.28 12.99L8.93 14.43A6.5 6.5 0 0 1 7.07 14.43L6.72 12.99A5.15 5.15 0 0 1 5.38 12.43L4.11 13.2A6.5 6.5 0 0 1 2.8 11.89L3.57 10.62A5.15 5.15 0 0 1 3.01 9.28L1.57 8.93A6.5 6.5 0 0 1 1.57 7.07L3.01 6.72A5.15 5.15 0 0 1 3.57 5.38L2.8 4.11A6.5 6.5 0 0 1 4.11 2.8L5.38 3.57A5.15 5.15 0 0 1 6.72 3.01Z" /><circle cx={8} cy={8} r={2.15} /></>,
  power: <><path d="M4.9 3.6a5.6 5.6 0 1 0 6.2 0" /><path d="M8 1.5v5.6" /></>,
  chat: <path d="M4 2.6h8a2.3 2.3 0 0 1 2.3 2.3v4.2a2.3 2.3 0 0 1-2.3 2.3H7.4l-2.5 2.2c-.3.3-.8.1-.8-.4v-1.8H4a2.3 2.3 0 0 1-2.3-2.3V4.9A2.3 2.3 0 0 1 4 2.6Z" />,
  chats: <><path d="M4.4 9.5H3.7l-1.6 1.4c-.3.2-.7 0-.7-.3V4.4a2 2 0 0 1 2-2h4.9a2 2 0 0 1 2 1.7" /><path d="M7.4 5.9h5.2a2 2 0 0 1 2 2v5.4c0 .4-.4.6-.7.3l-1.6-1.3H7.4a2 2 0 0 1-2-2V7.9a2 2 0 0 1 2-2Z" /></>,
  gauge: <><circle cx={8} cy={8} r={6.3} /><path d="M8.3 8.8 9 4.9" strokeWidth={1.5} /><circle cx={8.2} cy={9.1} r={1.15} {...solid} /><g {...solid}><circle cx={6.4} cy={4.7} r={0.6} /><circle cx={4.7} cy={6.2} r={0.6} /><circle cx={4.2} cy={8.4} r={0.6} /><circle cx={11.4} cy={6.2} r={0.6} /><circle cx={11.9} cy={8.4} r={0.6} /></g></>,
  bars: <><rect x={1.3} y={8} width={3.2} height={5.4} rx={0.9} /><rect x={6.4} y={5.3} width={3.2} height={8.1} rx={0.9} /><rect x={11.5} y={2.6} width={3.2} height={10.8} rx={0.9} /></>,
  tag: <><path d="M8.6 1.9h4.1a1.4 1.4 0 0 1 1.4 1.4v4.1c0 .5-.2 1-.6 1.3l-4.9 4.9a1.8 1.8 0 0 1-2.6 0L2.4 10a1.8 1.8 0 0 1 0-2.6l4.9-4.9c.3-.4.8-.6 1.3-.6Z" /><circle cx={11.1} cy={4.9} r={0.85} {...solid} /></>,
  palette: <><path d="M8 2.3c3.7 0 6.5 2.2 6.5 5 0 1.9-1.4 3-3.1 3-.9 0-1.6-.2-2.1.3-.7.8.4 1.7-.2 2.6-.3.5-.8.6-1.4.5-3.4-.3-6.2-2.6-6.2-5.9 0-3.2 2.9-5.5 6.5-5.5Z" /><g {...solid}><circle cx={4.7} cy={6.7} r={0.95} /><circle cx={7.6} cy={5} r={0.95} /><circle cx={10.9} cy={6.4} r={0.95} /><circle cx={5} cy={9.8} r={0.95} /></g></>,
  bell: <><path d="M8 1.9c2.4 0 4 1.8 4 4.1 0 2.8.8 3.7 1.6 4.6.4.5.1 1.2-.6 1.2H3c-.7 0-1-.7-.6-1.2C3.2 9.7 4 8.8 4 6c0-2.3 1.6-4.1 4-4.1Z" /><path d="M6.5 13.7c.3.5.8.8 1.5.8s1.2-.3 1.5-.8" /></>,
  sliders: <><path d="M1.7 4h6.5M12 4h2.3M1.7 8h1.9M7.4 8h6.9M1.7 12h6.5M12 12h2.3" /><circle cx={10.1} cy={4} r={1.6} /><circle cx={5.5} cy={8} r={1.6} /><circle cx={10.1} cy={12} r={1.6} /></>,
  phone: <><rect x={4.2} y={1.5} width={7.6} height={13} rx={1.9} /><path d="M7 12.6h2" /></>,
  cloud: <path d="M4.3 12.6a2.9 2.9 0 0 1-.5-5.8A4.2 4.2 0 0 1 12 6.3a3.2 3.2 0 0 1-.3 6.3Z" />,
  archive: <><path d="M2.7 5.7v6.2a1.7 1.7 0 0 0 1.7 1.7h7.2a1.7 1.7 0 0 0 1.7-1.7V5.7" /><rect x={1.6} y={2.4} width={12.8} height={3.3} rx={1} /><path d="M6.4 8.5h3.2" /></>,
  calendar: <><rect x={1.8} y={2.7} width={12.4} height={11} rx={2.3} /><path d="M2 5.9h12" strokeWidth={1.7} /><g {...solid}><circle cx={5} cy={8.6} r={0.7} /><circle cx={8} cy={8.6} r={0.7} /><circle cx={11} cy={8.6} r={0.7} /><circle cx={5} cy={11.2} r={0.7} /><circle cx={8} cy={11.2} r={0.7} /></g></>,
  folder: <path d="M1.7 5V4a1.7 1.7 0 0 1 1.7-1.7h2.4c.5 0 .9.2 1.2.5l.8.9h4.8a1.7 1.7 0 0 1 1.7 1.7v6.3a1.7 1.7 0 0 1-1.7 1.7H3.4a1.7 1.7 0 0 1-1.7-1.7ZM1.8 6.3h12.4" />,
  search: <><circle cx={6.9} cy={6.9} r={4.7} /><path d="m10.4 10.4 3.7 3.7" strokeWidth={1.6} /></>,
  sync: <><path d="M13.5 8A5.5 5.5 0 1 1 11.7 3.9" /><path d="M12 1.5v2.8H9.2" /></>,
  plus: <path d="M8 2.7v10.6M2.7 8h10.6" strokeWidth={1.5} />,
  check: <path d="m3 8.6 3.2 3.3L13 4.5" strokeWidth={1.7} />,
  close: <path d="m3.8 3.8 8.4 8.4M12.2 3.8l-8.4 8.4" strokeWidth={1.5} />,
  up: <path d="M8 13.2V3M3.7 7.1 8 2.8l4.3 4.3" strokeWidth={1.7} />,
  down: <path d="M8 2.8V13M3.7 8.9 8 13.2l4.3-4.3" strokeWidth={1.7} />,
  external: <path d="M9.3 2.5h4.2v4.2M13.3 2.7 7.6 8.4M6.7 3.7H4.3a1.9 1.9 0 0 0-1.9 1.9v6.1a1.9 1.9 0 0 0 1.9 1.9h6.1a1.9 1.9 0 0 0 1.9-1.9V9.3" />,
  copy: <><rect x={5.3} y={5.3} width={8.5} height={8.5} rx={2} /><path d="M10.7 3.3a1.9 1.9 0 0 0-1.5-.9H4.2a2 2 0 0 0-2 2v5c0 .6.3 1.2.9 1.5" /></>,
  trash: <><path d="M2.4 4.1h11.2M6 4V2.9c0-.5.4-.9.9-.9h2.2c.5 0 .9.4.9.9V4M3.7 4.3l.5 8.2a1.6 1.6 0 0 0 1.6 1.5h4.4a1.6 1.6 0 0 0 1.6-1.5l.5-8.2" /><path d="M6.5 6.8v4.5M9.5 6.8v4.5" strokeWidth={1.1} /></>,
  grip: <g {...solid}>{[4, 8, 12].flatMap((y) => [6, 10].map((x) => <circle key={`${x}${y}`} cx={x} cy={y} r={1.1} />))}</g>,
  more: <g {...solid}><circle cx={3.3} cy={8} r={1.25} /><circle cx={8} cy={8} r={1.25} /><circle cx={12.7} cy={8} r={1.25} /></g>,
  play: <path d="M4.6 3.3v9.4c0 .6.6.9 1.1.6l7.3-4.7a.7.7 0 0 0 0-1.2L5.7 2.7c-.5-.3-1.1 0-1.1.6Z" {...solid} />,
  help: <><circle cx={8} cy={8} r={6.5} strokeWidth={1.1} /><path d="M6.3 6.3c.1-1 .8-1.5 1.7-1.5 1 0 1.8.6 1.8 1.5 0 1.2-1.7 1.3-1.7 2.6" strokeWidth={1.2} /><circle cx={8.1} cy={11} r={0.75} {...solid} /></>,
  chevron: chevron("m5.7 2.8 5.2 5.2-5.2 5.2"),
  back: chevron("M10.3 2.8 5.1 8l5.2 5.2"),
  expand: chevron("m2.8 5.7 5.2 5.2 5.2-5.2"),
  collapse: chevron("m2.8 10.3 5.2-5.2 5.2 5.2"),
  pause: <path {...solid} fillRule="evenodd" d="M8 .9a7.1 7.1 0 1 1 0 14.2A7.1 7.1 0 0 1 8 .9ZM5.9 5v6c0 .3.2.5.5.5h.6c.3 0 .5-.2.5-.5V5c0-.3-.2-.5-.5-.5h-.6c-.3 0-.5.2-.5.5Zm2.7 0v6c0 .3.2.5.5.5h.6c.3 0 .5-.2.5-.5V5c0-.3-.2-.5-.5-.5h-.6c-.3 0-.5.2-.5.5Z" />,
  clear: <><circle cx={8} cy={8} r={6.9} {...solid} /><path d="m5.7 5.7 4.6 4.6M10.3 5.7l-4.6 4.6" style={{ stroke: "var(--under)" }} /></>,
  warning: <><path {...solid} d="M6.6 2.1a1.65 1.65 0 0 1 2.8 0l5.5 9.7a1.6 1.6 0 0 1-1.4 2.4H2.5a1.6 1.6 0 0 1-1.4-2.4Z" /><path d="M8 5.7v3.6M8 11.5v.1" strokeWidth={1.5} style={{ stroke: "var(--under)" }} /></>,
  done: <><circle cx={8} cy={8} r={6.9} {...solid} /><path d="m5 8.3 2.1 2.2L11 5.9" strokeWidth={1.5} style={{ stroke: "var(--under)" }} /></>,
  error: <><circle cx={8} cy={8} r={6.9} {...solid} /><path d="M8 4.6v3.9M8 11v.1" strokeWidth={1.6} style={{ stroke: "var(--under)" }} /></>,
} satisfies Record<string, ReactNode>;

export type IconName = keyof typeof drawings;

/** size 为默认字号下的像素；不写时与所在文字同高 */
export const Icon = ({ name, size, className = "" }: { name: IconName; size?: number; className?: string }) => (
  <svg className={`ui-icon ${className}`} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth={1.3} strokeLinecap="round" strokeLinejoin="round" aria-hidden style={size ? { width: `calc(${size}px * var(--scale))`, height: `calc(${size}px * var(--scale))` } : undefined}>
    {drawings[name]}
  </svg>
);
