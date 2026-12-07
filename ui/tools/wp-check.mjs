import puppeteer from "puppeteer";
const b = await puppeteer.launch({ headless: true, args: ["--no-sandbox", "--disable-gpu"] });
for (const [name, appearance] of [
  ["none", { theme: "daylight", accent: "blue", wallpaper: "none", type: "default", motion: false }],
  ["grid", { theme: "daylight", accent: "blue", wallpaper: "grid", type: "default", motion: false }],
  ["dots", { theme: "daylight", accent: "blue", wallpaper: "dots", type: "default", motion: false }],
]) {
  const p = await b.newPage();
  await p.setViewport({ width: 1440, height: 900 });
  await p.evaluateOnNewDocument((a) => localStorage.setItem("deepai-proxy.appearance", JSON.stringify(a)), appearance);
  await p.goto("http://127.0.0.1:8788/", { waitUntil: "networkidle2" });
  await p.waitForSelector(".app");
  // sample a background patch between cards
  const data = await p.evaluate(() => {
    const el = document.querySelector(".page");
    const r = el.getBoundingClientRect();
    return getComputedStyle(document.documentElement).getPropertyValue("--wallpaper-size").trim();
  });
  await p.screenshot({ path: `shots/wp-${name}.png`, clip: { x: 260, y: 860, width: 400, height: 30 } });
  console.log(name, "wallpaper-size:", data, "attrs:", await p.evaluate(() => document.documentElement.dataset.wallpaper ?? "theme"));
  await p.close();
}
await b.close();
