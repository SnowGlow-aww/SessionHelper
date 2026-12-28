/** 面板的会话页：代理、会话与等待处理的数量，各模型与 effort 的代理数，以及各会话。版式与措辞同原版 Views.swift。 */
import { useState, type CSSProperties, type ReactNode } from "react";
import { call, type Activity, type Agent, type CloudTask, type Session, type SessionOptions, type SessionsSummary, type Tool, type ToolIcon as Picture, type Workflow } from "@/api";
import { useClock, useSessions, useSettings } from "@/app";
import { language, t, tc } from "@/i18n";
import { elapsed } from "@/lib/format";
import { Badge, Card, Empty, Icon, Stat, StateDot, Stats, ToolIcon, useIconLook } from "@/ui";
import { List } from "./list";

const active = (state: Activity) => state !== "idle";
const dot = (state: Activity) => (state === "busy" || state === "other" ? "running" : state);
const toolName: Record<Tool, string> = {
  claude: "Claude Code", codex: "Codex", antigravity: "Antigravity", opencode: "OpenCode", pi: "Pi", dsh: "DeepSeek Harness", ftai: "FtAi", grokbuild: "Grok Build",
};

export function SessionsPage() {
  const { sessions, summary, loaded } = useSessions(), { app: settings } = useSettings(), options = settings.sessions;
  const shown = options.showIdle ? sessions : sessions.filter((session) => active(session.state));
  // 连续的空闲会话之间不加分隔线
  const ruled = (session: Session, next?: Session) => next !== undefined && (active(session.state) || active(next.state));
  return (
    <>
      {options.showSummary && <Summary summary={summary} />}
      <Card>
        {shown.length === 0 ? <Empty>{!loaded ? t("正在读取…") : sessions.length === 0 ? t("当前没有打开的会话") : t("当前没有运行中的会话")}</Empty>
          : <List label={t("会话")}>{shown.map((session, index) => (
            <div key={session.id} className="session" data-ruled={ruled(session, shown[index + 1]) || undefined}>
              {active(session.state) || (options.showCloud && session.cloud.length > 0) ? <Block session={session} options={options} /> : <Idle session={session} options={options} />}
            </div>
          ))}</List>}
      </Card>
    </>
  );
}

function Summary({ summary }: { summary: SessionsSummary }) {
  const { waiting, uses, agents } = summary;
  return (
    // 有会话等待处理时，该项带底色，最先看到
    <Card>
      <Stats>
        <Stat title={t("运行中的代理")} value={agents} detail={t("{0} 个 workflow", summary.workflows)} />
        <Stat title={t("运行中的会话")} value={summary.running} detail={t("共打开 {0} 个", summary.open)} />
        <Stat title={t("等待处理")} value={waiting.length} detail={waiting.length ? waiting.join(t("、")) : t("无")} warns={waiting.length > 0} />
      </Stats>
      {uses.length > 0 && (
        <div className="uses">{uses.map(({ usage, count }) => (
          <div key={`${usage.model}/${usage.effort}`} title={usage.model ?? t("尚未取得模型")}>
            <span>{usage.modelName}</span><span>{usage.effortName}</span>
            <i aria-hidden><b style={{ width: `max(4px, ${(count / Math.max(agents, 1)) * 100}%)` }} /></i>
            <span>{count}</span>
          </div>
        ))}</div>
      )}
    </Card>
  );
}

/** 随时间改变的一段文字 */
const Elapsed = ({ since }: { since: number | null }) => <>{useClock((now) => elapsed(since, now))}</>;

/** 一个会话：图标、名称与模型各占一行，其下为 workflow 与代理 */
function Block({ session, options }: { session: Session; options: SessionOptions }) {
  const cloud = options.showCloud ? session.cloud : [], waits = session.state === "waiting";
  const facts = [...(options.showModel ? [session.usage.modelName] : []), ...(options.showEffort ? [session.usage.effortName] : []), ...(options.showCommands && session.commands > 0 ? [t("后台命令 {0} 个", session.commands)] : [])];
  const reason = { question: t("有提问等待回答"), permission: t("请求授权"), other: t("等待处理") }[session.reason ?? "other"];
  return (
    <>
      <Open session={session} options={options} className="session-head">
        {options.showTags ? <Tile session={session} /> : <StateDot state={dot(session.state)} label={session.label} />}
        <span className="session-text">
          <span className="session-line">
            <strong>{session.name}</strong>
            {options.showTags && session.ultracode && <Badge>Ultracode</Badge>}
            {options.showTime && <span className={waits ? "session-time ui-warns" : "session-time"}>{session.state === "busy" ? <Elapsed since={session.stateSince} /> : session.state === "background" ? t("后台") : waits ? t("等待处理") : session.label}</span>}
          </span>
          {(facts.length > 0 || waits) && <span className="session-facts">{waits && <span className="ui-warns">{reason}</span>}{facts.map((fact) => <span key={fact}>{fact}</span>)}</span>}
        </span>
      </Open>
      {(session.workflows.length > 0 || session.agents.length > 0 || cloud.length > 0) && (
        <div className="session-parts" data-plain={!options.showTags || undefined}>
          {branches([
            ...session.workflows.map((workflow) => ({ key: workflow.id, depth: 0, row: <Flow workflow={workflow} options={options} /> })),
            ...cloud.map((task) => ({ key: task.id, depth: 0, row: <Cloud task={task} /> })),
            ...session.agents.map((agent) => ({ key: agent.id, depth: agent.depth, row: <AgentRow agent={agent} options={options} /> })),
          ])}
        </div>
      )}
    </>
  );
}

/** 自会话引向其下各行的连线，表明从属关系。每行画自己的一段：同级还有下一行时（data-more）继续向下，否则在此转弯结束 */
function branches(rows: { key: string; depth: number; row: ReactNode }[]) {
  return rows.map(({ key, depth, row }, at) => (
    <div key={key} className="branch" style={{ "--depth": depth } as CSSProperties}>
      {Array.from({ length: depth + 1 }, (_, level) => <i key={level} aria-hidden style={{ "--level": level } as CSSProperties} data-turns={level === depth || undefined} data-more={rows.slice(at + 1).find((next) => next.depth <= level)?.depth === level || undefined} />)}
      {row}
    </div>
  ));
}

/** 空闲的会话：一行，图标与文字都较淡 */
const Idle = ({ session, options }: { session: Session; options: SessionOptions }) => (
  <Open session={session} options={options} className="session-head session-idle">
    {options.showTags ? <span className="session-idle-icon"><ToolIcon app={session.tool} size={16} /></span> : <StateDot state="idle" label={session.label} />}
    <span className="session-name">{session.name}</span>
    <span className="session-facts">{options.showModel && <span>{session.usage.modelName}</span>}{options.showEffort && <span>{session.usage.effortName}</span>}</span>
    {options.showTime && <span className="session-time">{session.label}</span>}
  </Open>
);

/** 点按时在对应应用中打开，并提供完整的说明 */
function Open({ session, options, className, children }: { session: Session; options: SessionOptions; className: string; children: ReactNode }) {
  const opens = options.openOnClick && session.openable, tool = toolName[session.tool];
  const since = session.stateSince === null ? t("未知") : new Date(session.stateSince).toLocaleTimeString(language() === "en" ? "en-US" : "zh-Hans", { hour: language() === "en" ? "numeric" : "2-digit", minute: "2-digit" });
  const details = [session.name, t("工具：{0}", tool), t("状态：{0}，自 {1} 起", session.label, since), t("模型：{0}，effort：{1}", session.usage.model ?? t("未知"), session.usage.effort ?? t("未知")), t("进程 {0}", session.pid), ...(opens ? [t("点按可在 {0} 中打开", tool)] : [])].join("\n");
  return opens ? <button type="button" className={className} title={details} onClick={() => void call("session_open", { id: session.id }).catch(() => undefined)}>{children}</button> : <div className={className} title={details}>{children}</div>;
}

/** 工具图标，右下角的标记表示状态。桌面应用自身的图标不另加底色 */
function Tile({ session }: { session: Session }) {
  const framed = (useIconLook(session.tool) as Picture["look"]) !== "picture";
  return <span className="session-tile" data-framed={framed || undefined}><ToolIcon app={session.tool} size={framed ? 18 : 30} /><StateDot state={dot(session.state)} label={session.label} size={10} /></span>;
}

/** 用户展开或收起过的 workflow。面板隐藏、换页之后仍然保留 */
const toggled = new Set<string>();

function Flow({ workflow, options }: { workflow: Workflow; options: SessionOptions }) {
  const [changed, setChanged] = useState(() => toggled.has(workflow.id)), expanded = changed !== options.expandWorkflows, { agents, finished, failed, limited } = workflow, running = agents.filter((agent) => agent.outcome === null);
  const counts = [t("运行 {0}", running.length), t("完成 {0}", finished), ...(failed > 0 ? [t("失败 {0}", failed)] : [])];
  const phases = [...new Set(agents.map((agent) => agent.phase ?? ""))].map((phase) => [phase, agents.filter((agent) => (agent.phase ?? "") === phase)] as const);
  const toggle = () => { if (changed) toggled.delete(workflow.id); else toggled.add(workflow.id); setChanged(!changed); };
  return (
    <div className="flow">
      <button type="button" className="flow-head" aria-expanded={expanded} onClick={toggle} title={[t("workflow：{0}", workflow.name), counts.join(t("，")), ...(limited > 0 ? [t("{0} 个代理因请求出错停下，多为达到用量上限，恢复后会重试", limited)] : [])].join("\n")}>
        <span className="flow-name">{workflow.name}</span><Icon name="chevron" className="turns" /><span className="flow-counts">{[...counts, ...(limited > 0 ? [t("受限 {0}", limited)] : [])].map((text) => <span key={text}>{text}</span>)}</span>
        {options.showTime && <span className="session-time"><Elapsed since={workflow.startedAt} /></span>}
      </button>
      {expanded
        ? agents.length > 0 && <div className="flow-agents">{phases.map(([phase, agents]) => <div key={phase}>{phase && <h3>{phase}</h3>}{agents.map((agent) => <AgentRow key={agent.id} agent={agent} options={options} marked />)}</div>)}</div>
        // 每个代理一格，按启动的次序
        : <><div className="flow-cells" aria-hidden>{agents.map((agent) => <i key={agent.id} data-outcome={agent.outcome ?? "running"} />)}</div>{(options.showModel || options.showEffort) && workflow.uses.length > 0 && <div className="flow-uses">{workflow.uses.map(({ usage, count }) => <span key={`${usage.model}/${usage.effort}`}>{options.showModel && usage.modelName}{options.showEffort && <span>{usage.effortName}</span>}<span>× {count}</span></span>)}</div>}</>}
    </div>
  );
}

function Cloud({ task }: { task: CloudTask }) {
  const details = [task.title, task.state ? t("在云端运行，{0}", task.label) : t("在云端运行"), t("点按可在浏览器中打开")].join("\n");
  return (
    <button type="button" className="agent" title={details} onClick={() => void call("cloud_open", { id: task.id }).catch(() => undefined)}>
      <Icon name="cloud" /><span className="agent-name">{task.title}</span><span className={task.state === "waiting" ? "session-time ui-warns" : "session-time"}>{task.state ? task.label : t("云端")}</span>
    </button>
  );
}

/** marked 为标明正在运行还是已结束 */
function AgentRow({ agent, options, marked = false }: { agent: Agent; options: SessionOptions; marked?: boolean }) {
  // 超过设定的时长没有新输出时标明
  const quiet = useClock((now) => (agent.outcome === null && options.quietMinutes > 0 && agent.lastActivity !== null && now - agent.lastActivity > options.quietMinutes * 60_000 ? elapsed(agent.lastActivity, now) : null));
  const ending = agent.outcome && { done: t("已完成"), failed: tc("失败", "状态"), limited: tc("受限", "状态") }[agent.outcome];
  const details = [agent.title, ...(agent.outcome === "limited" ? [t("因请求出错停下，多为达到用量上限，恢复后会重试")] : ending ? [ending] : []), ...(agent.usage.model ? [t("模型：{0}", agent.usage.model)] : []), ...(quiet ? [t("最近输出：{0}前", quiet)] : [])].join("\n");
  return (
    <div className="agent" data-over={agent.outcome ?? undefined} title={details}>
      {marked && (ending ? <span className="agent-end" role="img" aria-label={ending}><Icon name={agent.outcome === "done" ? "check" : "close"} /></span> : <StateDot state="running" label={t("运行中")} size={7} />)}
      <span className="agent-name">{agent.title}</span>
      {quiet && <span className="agent-quiet">{t("{0}无输出", quiet)}</span>}
      <span className="agent-use">
        {options.showModel && <span className="agent-model">{agent.usage.modelName}</span>}
        {options.showEffort && <span className="agent-effort">{agent.usage.effortName}</span>}
        {options.showTime && <span className="agent-time">{agent.outcome ? elapsed(agent.startedAt, agent.endedAt ?? Date.now()) : <Elapsed since={agent.startedAt} />}</span>}
      </span>
    </div>
  );
}
