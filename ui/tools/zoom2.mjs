import puppeteer from "puppeteer";
const b = await puppeteer.launch({ headless: true, args: ["--no-sandbox", "--disable-gpu"] });
const p = await b.newPage();
await p.setViewport({ width: 1440, height: 900, deviceScaleFactor: 4 });
await p.evaluateOnNewDocument(() => {
  localStorage.setItem("deepai-proxy.appearance", JSON.stringify({ theme: "daylight", accent: "blue", density: "comfortable", motion: true }));
});
await p.goto("http://127.0.0.1:8788/", { waitUntil: "networkidle2" });
await p.waitForSelector(".app");
await new Promise((r) => setTimeout(r, 900));
await p.screenshot({ path: "shots/zoom-chip-light.png", clip: { x: 1230, y: 20, width: 140, height: 50 } });
const style = await p.evaluate(() => {
  const span = [...document.querySelectorAll("span")].find((n) => n.textContent === "74" && n.className === "mono");
  if (!span) return null;
  const st = getComputedStyle(span);
  return { decoration: st.textDecorationLine, borderBottom: st.borderBottomWidth, font: st.fontFamily, color: st.color };
});
console.log(JSON.stringify(style));
await b.close();
