"use strict";
// 只用于显示通知：不缓存任何内容，也不拦截页面的请求。
// 支持声明式网页推送的浏览器（Safari 18.4 及以上）直接显示通知，不经过此处。

self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) => event.waitUntil(self.clients.claim()));

self.addEventListener("push", (event) => {
  let given;
  try { given = event.data.json().notification; } catch { /* 无法识别时仍须显示一条，否则浏览器会撤销授权 */ }
  const { title, navigate, ...options } = given || {};
  event.waitUntil(self.registration.showNotification(title || "Sessions Helper", { ...(given ? options : { body: /^en/i.test(self.navigator?.language || "") ? "New notification" : "有新的通知" }), icon: "/apple-touch-icon.png", data: { navigate } }));
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  event.waitUntil(open(event.notification.data?.navigate));
});

async function open(address) {
  let url = new URL("/", self.location.origin);
  try { const given = new URL(address || "/", url); if (given.origin === url.origin) url = given; } catch { /* 打开首页 */ }
  const pages = await self.clients.matchAll({ type: "window", includeUncontrolled: true }), page = pages.find((p) => p.focused) || pages[0];
  if (page) try { await page.focus(); await page.navigate(url.href); return; } catch { /* 此页面无法导航，另开一页 */ }
  await self.clients.openWindow(url.href);
}

// 浏览器更换了订阅。此时可能不在同一局域网而无法告知 Mac，下次打开页面时由 push.js 补上
self.addEventListener("pushsubscriptionchange", (event) => event.waitUntil(renew(event).catch(() => {})));

async function renew(event) {
  let next = event.newSubscription;
  if (!next) {
    let key = event.oldSubscription?.options?.applicationServerKey;
    if (!key) key = (await (await fetch("/api/push")).json()).key;
    next = await self.registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
  }
  const { endpoint, keys } = next.toJSON();
  await fetch("/api/push", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ endpoint, p256dh: keys.p256dh, auth: keys.auth }) });
}
