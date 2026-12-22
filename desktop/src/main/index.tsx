// 主窗口：左为导航，右为当前页。左上角一抹极淡的主题色，使玻璃有所映照。
import { useEffect, useState } from "react";
import type { MainPage } from "@/api";
import { useNavigation, useUi } from "@/app";
import { UsagePage } from "@/usage";
import { dialogOpen } from "./modal";
import { Pricing } from "./pricing";
import { Settings } from "./settings";
import { Sidebar } from "./Sidebar";
import "./main.css";

/** 已处理过的换页要求。语言改变时整个界面重建，此时留在原来的页，因此记在组件之外 */
let handled: number | null = null;

export default function MainWindow() {
  const wanted = useNavigation(), [ui, setUi] = useUi();
  // 首次绘制以 Rust 给出的为准。用量页的筛选由此保留，换页后再回来时不变；所选的范围与指标另由 useUi 记住
  const [page, setPage] = useState<MainPage>(handled === null ? wanted.page : ui.windowPage);
  const [filter, setFilter] = useState<{ app: string | null; session: string | null }>({ app: null, session: handled === null ? wanted.session : null });
  const open = (next: MainPage) => { setPage(next); setUi({ windowPage: next }); };

  useEffect(() => {
    const first = handled === null;
    if (handled === wanted.request) return;
    handled = wanted.request;
    // 有对话框时不换页，以免丢失其中未保存的内容
    if (first || dialogOpen()) return;
    open(wanted.page);
    if (wanted.page === "usage") setFilter({ app: null, session: wanted.session });
  }, [wanted.request]);

  return (
    <div className="m-window">
      <div className="m-ambient" data-ambient="" aria-hidden="true" />
      <Sidebar page={page} onOpen={open} />
      <div className="m-content" key={page}>
        {page === "usage" ? <UsagePage filter={filter} onFilter={setFilter} onOpen={open} /> : page === "pricing" ? <Pricing /> : <Settings page={page} onOpen={open} />}
      </div>
    </div>
  );
}
