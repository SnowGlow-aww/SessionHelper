// 各设置页：正文由清单绘制（FormView），清单中写明 slot 之处放入本目录的专用部件。
// 部件没有内容时给出 null，清单随即略去该处，因此“有无内容”在此判断，不在部件之内。
import type { FormSlot, MainPage } from "@/api";
import type { ReactNode } from "react";
import { FormView } from "@/app";
import { t } from "@/i18n";
import { Button, Page } from "@/ui";
import { more, Row, Section } from "../parts";
import { title } from "../Sidebar";
import { useBackupSlots } from "./backup";
import { useGeneralSlots } from "./general";
import { useNotifySlot } from "./notify";
import { usePhoneSlots } from "./phone";
import { useThemeSlot } from "./theme";
import { useUsageSlots } from "./usage";

type Slots = Partial<Record<FormSlot, ReactNode>>;
interface Props { page: MainPage; onOpen: (page: MainPage) => void }

/** 主窗口的页与清单的节 */
const sections: Partial<Record<MainPage, string>> = { theme: "appearance", performance: "watch", usageSettings: "usage", backup: "backups" };
const none = (): Slots => ({});
const sources: Partial<Record<MainPage, () => Slots>> = {
  theme: useThemeSlot, alerts: () => useNotifySlot("alerts"), performance: () => useNotifySlot("watch"), usageSettings: useUsageSlots, phone: usePhoneSlots, backup: useBackupSlots, general: useGeneralSlots,
};

/** page 改变时整个部件重建（由主窗口的 key 保证），因此可以按页选用不同的 hook */
export function Settings({ page, onOpen }: Props) {
  const slots = (sources[page] ?? none)();
  // 清单之外的一节，排在其后
  const pricing = page === "usageSettings" && <Section title={t("定价")}><Row title={t("模型单价")} help={t("按模型设置每百万 Token 的价格，可从 models.dev 或 modelinfo.dev 同步。")}><Button onClick={() => onOpen("pricing")}>{t("管理定价")}</Button></Row></Section>;
  return <Page title={title(page)}><FormView section={sections[page] ?? page} slots={slots} {...more({ tail: pricing })} /></Page>;
}
