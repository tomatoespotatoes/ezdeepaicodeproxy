import puppeteer from "puppeteer";
const b = await puppeteer.launch({ headless: true, args: ["--no-sandbox", "--disable-gpu"] });
for (const theme of ["midnight", "paper"]) {
  const p = await b.newPage();
  await p.setViewport({ width: 1440, height: 900, deviceScaleFactor: 4 });
  await p.evaluateOnNewDocument((t) => {
    localStorage.setItem("deepai-proxy.appearance", JSON.stringify({ theme: t, accent: "blue", wallpaper: "theme", type: "default", motion: true }));
  }, theme);
  await p.goto("http://127.0.0.1:8788/", { waitUntil: "networkidle2" });
  await p.waitForSelector(".app");
  await new Promise((r) => setTimeout(r, 700));
  await p.screenshot({ path: `shots/brand-${theme}.png`, clip: { x: 0, y: 0, width: 260, height: 100 } });
  await p.close();
  console.log("brand", theme);
}
await b.close();
