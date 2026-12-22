"use strict";
// 接收通知：订阅浏览器的推送服务，并把订阅告知 Mac。不含界面，出错时抛出带说明的 Error。
//   Push.state()    "unsupported" 不支持；"install" 须先添加到主屏幕（iPhone 与 iPad）；"denied" 已禁止；"off" 未开启；"on" 已开启
//   Push.enable()   开启，须在点按时直接调用
//   Push.disable()  关闭
//   Push.test()     请 Mac 发一条测试通知
//   Push.refresh()  登录后调用一次：先前已开启而订阅缺失或失效时补上，不询问、不报错，返回 state()

window.Push = (() => {
  const T = (text) => (window.STRINGS?.[text] ?? text).replace("{device}", () => window.DEVICE ?? "");
  const supported = () => window.isSecureContext && "serviceWorker" in navigator && "PushManager" in window && "Notification" in window;
  const apple = () => /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
  const installed = () => navigator.standalone === true || matchMedia("(display-mode: standalone)").matches;

  // 已告知 Mac 的订阅地址；"off" 为用户主动关闭，此后不自动补上
  const note = {
    get: () => { try { return localStorage.getItem("push") || ""; } catch { return ""; } },
    set: (value) => { try { localStorage.setItem("push", value); } catch { /* 记不住时，下次打开再核对 */ } },
  };

  async function ask(path, body) {
    let response;
    try {
      response = await fetch(path, { signal: AbortSignal.timeout(30000), ...(body && { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }) });
    } catch { throw new Error(T("无法连接 {device}，请稍后重试")); }
    const result = await response.json().catch(() => ({}));
    if (!response.ok) throw new Error(result.error || T("请求失败，请重试"));
    return result;
  }

  const bytes = (text) => Uint8Array.from(atob(text.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));
  const current = async () => (await navigator.serviceWorker.getRegistration("/"))?.pushManager.getSubscription() ?? null;
  // 浏览器没有给出所用的密钥时，视为相同
  const matches = (subscription, key) => {
    const used = subscription.options?.applicationServerKey;
    return !used || String(new Uint8Array(used)) === String(bytes(key));
  };

  async function subscribe() {
    const { on, key } = await ask("/api/push");
    let step = T("无法启用通知。请确认已在手机上信任证书");
    try {
      await navigator.serviceWorker.register("/sw.js", { updateViaCache: "none" });
      const { pushManager } = await navigator.serviceWorker.ready;
      step = T("无法连接推送服务。请检查手机的网络后重试");
      let subscription = await pushManager.getSubscription();
      // Mac 没有记录时，可能是推送服务已宣告失效而浏览器尚不知道，因此另行订阅，不再登记原来的
      if (subscription && !(on && matches(subscription, key))) { await subscription.unsubscribe(); subscription = null; }
      subscription ||= await pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: bytes(key) });
      step = "";
      const { endpoint, keys } = subscription.toJSON();
      await ask("/api/push", { endpoint, p256dh: keys.p256dh, auth: keys.auth });
      note.set(endpoint);
    } catch (error) {
      if (!step) throw error;
      throw new Error(error.name === "NotAllowedError" ? T("未允许通知。请在系统设置中允许后重试") : step, { cause: error });
    }
  }

  async function state() {
    if (!supported()) return apple() && !installed() ? "install" : "unsupported";
    if (Notification.permission === "denied") return "denied";
    if (Notification.permission !== "granted") return "off";
    const subscription = await current();
    if (!subscription) return "off";
    // 暂时无法询问 Mac 时，以浏览器的订阅为准
    try { const { on, key } = await ask("/api/push"); return on && matches(subscription, key) ? "on" : "off"; } catch { return "on"; }
  }

  async function enable() {
    if (!supported()) throw new Error(apple() && !installed() ? T("请先将此页面添加到主屏幕，再从主屏幕打开") : T("此浏览器不支持通知"));
    // 须在点按后立即询问，其间不能等待其他请求
    const answer = await Notification.requestPermission();
    if (answer === "denied") throw new Error(T("通知已被禁止。请在系统设置中允许后重试"));
    if (answer !== "granted") throw new Error(T("未允许通知，请重试"));
    await subscribe();
  }

  async function disable() {
    note.set("off");
    // 先告知 Mac；此时无法连接也取消浏览器的订阅，Mac 下次发送时会得知已失效
    let trouble;
    try { await ask("/api/push/off", {}); } catch (error) { trouble = error; }
    if (supported() && (await (await current())?.unsubscribe().catch(() => false))) return;
    if (trouble) throw trouble;
  }

  async function refresh() {
    try {
      if (supported() && Notification.permission === "granted" && note.get() !== "off") {
        const subscription = await current(), { on, key } = await ask("/api/push");
        if (!subscription || !on || !matches(subscription, key) || subscription.endpoint !== note.get()) await subscribe();
      }
    } catch { /* 下次打开时再试 */ }
    return state();
  }

  return { state, enable, disable, test: async () => { await ask("/api/push/test", {}); }, refresh };
})();
