// 各部件的样张，见同目录的 index.html。文字只供核对外观，不译。
import { useState } from "react";
import { createRoot } from "react-dom/client";
import { FormView, start } from "@/app";
import { Ambient, Badge, Button, Card, Chip, ColorField, DataTable, Dialog, GlassButton, Group, HelpTip, Icon, Labeled, Menu, NamesField, Notice, NumberField, Page, Pager, Popover, PrimaryButton, QuietButton, Row, SearchField, Segments, Select, StateDot, Stat, Stats, Switch, TextField, TimeField, ToolIcon, useToast, type Order } from "..";
import "@/styles/index.css";

interface R { id: string; name: string; tokens: number; cost: string; child?: boolean }
const rows: R[] = [{ id: "a", name: "Opus 5.6", tokens: 244, cost: "$192.90" }, { id: "a1", name: "xhigh", tokens: 201, cost: "$158.91", child: true }, { id: "a2", name: "high", tokens: 42, cost: "$33.99", child: true }, ...["Haiku 5.5", "GPT-5 Codex", "Gemini 4 Neon", "Sonnet 5.6"].map((name, i) => ({ id: name, name, tokens: 82 - i * 20, cost: `$${13 - i}.30` }))];

function Gallery() {
  const [seg, setSeg] = useState("b"), [tool, setTool] = useState("all"), [on, setOn] = useState(true), [off, setOff] = useState(false), [pick, setPick] = useState("models.dev"), [n, setN] = useState(5), [text, setText] = useState(""), [chip, setChip] = useState(true), [time, setTime] = useState(1380), [color, setColor] = useState("#ce8cb9"), [names, setNames] = useState(["构建"]);
  const [order, setOrder] = useState<Order>({ column: "tokens", ascending: false }), [page, setPage] = useState(0), [size, setSize] = useState(20), [toast, say] = useToast();
  const [open, setOpen] = useState<"" | "alert" | "form">(new URLSearchParams(location.search).get("open") as "alert" | null ?? "");
  const list = ["models.dev", "modelinfo.dev"].map((value) => ({ value, title: value }));
  return (
    <>
      <Ambient />
      <Page title="部件" bar={<>
        <Segments label="范围" value={seg} onChange={setSeg} items={[["a", "当天"], ["b", "7 天"], ["c", "30 天"], ["d", "全部"]].map(([value, title]) => ({ value: value!, title: title! }))} />
        <Popover trigger={<Icon name="calendar" size={14} />} label="自定义"><strong className="ui-popover-title">自定义时间</strong><div>由此选择起止日期。</div></Popover>
        <Segments label="工具" value={tool} onChange={setTool} items={[{ value: "all", title: "全部" }, { value: "claude", title: "Claude Code", iconOnly: true, icon: <ToolIcon app="claude" /> }, { value: "codex", title: "Codex", iconOnly: true, icon: <ToolIcon app="codex" /> }, { value: "agy", title: "Antigravity", iconOnly: true, icon: <ToolIcon app="agy" /> }]} />
        <SearchField prompt="搜索模型" value={text} onChange={setText} width={150} />
        <GlassButton icon={<Icon name="sync" />} label="同步" onClick={() => say("已同步 12 个请求")}>同步</GlassButton>
        <Menu trigger={<Icon name="sliders" size={14} />} label="更多" items={[{ title: "列", onSelect: () => undefined, checked: true }, { title: "导出…", onSelect: () => undefined }, { title: "删除", danger: true, note: "删除后不能恢复", onSelect: () => undefined }]} />
      </>}>
        <div style={{ padding: "4px 20px 40px 20px", display: "grid", gap: 18 }}>
          <div style={{ display: "grid", gridTemplateColumns: "repeat(4, 1fr)", gap: 8 }}>
            <Card><Stats columns={4}><Stat title="Tokens" value="383M" detail="输出 1.2M" /><Stat title="费用" value="$225.23" detail="每次 $0.06" /><Stat title="等待处理" value="1" detail="修复分页边界" warns /><Stat title="内存" value="11.5 GB" detail="内存压力 82%，告急" detailWarns /></Stats></Card>
          </div>
          <Card><div style={{ padding: 16, display: "flex", flexWrap: "wrap", gap: 12, alignItems: "center" }}>
            <Button>复制并自定义</Button><Button small>继续运行</Button><Button danger>删除</Button><Button busy>同步</Button><Button disabled>不可用</Button><PrimaryButton onClick={() => setOpen("form")}>打开对话框</PrimaryButton><PrimaryButton disabled>保存</PrimaryButton><Button onClick={() => setOpen("alert")}>确认…</Button>
            <QuietButton label="删除"><Icon name="trash" /></QuietButton><Badge>Ultracode</Badge><Badge>5</Badge><Chip checked={chip} onChange={setChip}>金额</Chip><Chip checked={!chip} onChange={() => setChip(!chip)}>Token</Chip><StateDot state="running" label="" /><StateDot state="background" label="" /><StateDot state="waiting" label="" /><StateDot state="idle" label="" />
            <HelpTip title="占比">占所选范围内 Tokens 的比例，与指标无关。</HelpTip>
          </div></Card>
          <Card>
            <div style={{ padding: "10px 15px 4px" }}><Segments label="列表" value={seg} onChange={setSeg} items={[{ value: "a", title: "模型", count: 5 }, { value: "b", title: "工具", count: 3 }, { value: "c", title: "会话", count: 7 }, { value: "d", title: "请求明细", count: 1200 }]} /></div>
            <DataTable<R> label="模型" rows={rows} rowKey={(row) => row.id} order={order} onOrder={setOrder} isChild={(row) => !!row.child} onOpen={(row) => say(row.name)} onDelete={(row) => say(`删除 ${row.name}`)} menu={(row) => [{ title: `查看 ${row.name}`, onSelect: () => say(row.name) }]} columns={[
              { id: "name", title: "模型", width: 210, sorts: true, cell: (row) => <span style={{ paddingLeft: row.child ? 39 : 0, fontWeight: row.child ? 400 : 500 }}>{row.name}</span> }, { id: "tokens", title: "Tokens", width: 66, sorts: true, cell: (row) => `${row.tokens}M` },
              { id: "share", title: "占比", width: 96, help: "占所选范围内 Tokens 的比例。", cell: () => "63.7%" }, { id: "cost", title: "费用", width: 84, sorts: true, cell: (row) => row.cost },
            ]} />
            <Pager total={1200} unit="条" page={page} size={size} sizes={[20, 50, 100]} onPage={setPage} onSize={setSize} />
          </Card>
          <Card><div style={{ padding: 16, display: "flex", flexWrap: "wrap", gap: "14px 10px", color: "var(--text)" }}>{(["window", "menuBar", "tray", "gear", "power", "chat", "chats", "gauge", "bars", "tag", "palette", "bell", "sliders", "phone", "cloud", "archive", "calendar", "folder", "search", "sync", "plus", "check", "close", "up", "down", "external", "copy", "trash", "more", "play", "help", "chevron", "back", "expand", "collapse", "pause", "clear", "warning", "done", "error"] as const).map((name) => <Icon key={name} name={name} size={20} />)}</div></Card>
          <div className="ui-form">
            <Group title="需要操作" note="说明收进问号。">
              <Row title="会话提问时"><Switch label="会话提问时" checked={on} onChange={setOn} /></Row>
              <Row title="代理长时间没有新输出时" note="时长在“会话”页设定，目前为 10 分钟。" pinned><Switch label="代理" checked={off} onChange={setOff} /></Row>
              <Row title="等待多久后提醒" note="超过此时长才提醒。"><NumberField label="等待" value={n} min={0} max={600} step={1} unit="秒" zero="立即" onChange={setN} /></Row>
              <Row title="来源"><Select label="来源" width={150} value={pick} options={list} onChange={setPick} /></Row>
              <Row title="不可用" disabled><Select label="来源" width={150} value={pick} options={list} onChange={setPick} disabled /></Row>
              <Row title="开始"><TimeField label="开始" value={time} onChange={setTime} /></Row>
              <Row title="强调色"><ColorField label="强调色" value={color} onChange={setColor} /></Row>
              <Row title="数据目录"><TextField label="目录" width={200} value={text} onChange={setText} prompt="~/.claude" /><Button>选择…</Button></Row>
              <Row title="静音的会话" wide><NamesField label="静音" value={names} onChange={setNames} /></Row>
              <Row><Notice tone="warning">系统未允许 Sessions Helper 发送通知</Notice><Button>打开系统设置</Button></Row>
              <Row><Notice tone="done">已导出</Notice></Row><Row><Notice tone="error">无法写入文件</Notice></Row>
            </Group>
          </div>
        </div>
      </Page>
      <Dialog open={open === "form"} onClose={() => setOpen("")} title="新增定价" actions={<><Button onClick={() => setOpen("")}>取消</Button><PrimaryButton onClick={() => setOpen("")}>保存</PrimaryButton></>}>
        <Labeled title="模型 ID"><TextField mono label="模型 ID" value={text} onChange={setText} prompt="claude-opus-5-6" /></Labeled><Labeled title="来源"><Select label="来源" value={pick} options={list} onChange={setPick} /></Labeled><Labeled title="输入" error="须为非负的数"><TextField label="输入" invalid value="-1" onChange={() => undefined} /></Labeled>
      </Dialog>
      <Dialog alert open={open === "alert"} onClose={() => setOpen("")} title="恢复此备份？" actions={<><Button onClick={() => setOpen("")}>取消</Button><PrimaryButton onClick={() => setOpen("")}>恢复并重新启动</PrimaryButton></>}>将以 12 月 22 日的备份替换现有的设置、用量数据与干预记录，并重新启动 Sessions Helper。</Dialog>
      {toast}
    </>
  );
}

/** ?section=alerts：一节设置，各专用部件的位置以虚框标出 */
const section = new URLSearchParams(location.search).get("section");
const Slot = ({ name }: { name: string }) => <Row title={<span style={{ color: "var(--tertiary)" }}>{name}</span>} />;
const slots = Object.fromEntries((["notifyStatus", "themeActions", "themeEditor", "usageActions", "rateStatus", "phoneStatus", "phoneDevices", "backupActions", "backupItems", "loginItem", "settingsFile", "dataFolder", "about"] as const).map((name) => [name, <Slot name={name} />]));
const Section = () => <><Ambient /><Page title={section!}><FormView section={section!} slots={slots} /></Page></>;

await start();
createRoot(document.getElementById("root")!).render(section ? <Section /> : <Gallery />);
document.documentElement.dataset.ready = "";
