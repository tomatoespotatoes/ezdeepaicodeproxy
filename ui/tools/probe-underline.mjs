import puppeteer from "puppeteer";
const b = await puppeteer.launch({ headless: true, args: ["--no-sandbox", "--disable-gpu"] });
const p = await b.newPage();
await p.setViewport({ width: 1440, height: 900 });
await p.goto("http://127.0.0.1:8788/", { waitUntil: "networkidle2" });
await p.waitForSelector(".app");
await p.evaluate(() => {
  [...document.querySelectorAll(".nav-item")].find((n) => (n.textContent ?? "").includes("Keys"))?.click();
});
await new Promise((r) => setTimeout(r, 800));
const info = await p.evaluate(() => {
  const out = [];
  for (const node of document.querySelectorAll("*")) {
    const text = (node.textContent ?? "").trim();
    if (text.length > 0 && text.length < 6 && /^\d+(\.\d+)?$/.test(text)) {
      const st = getComputedStyle(node);
      const r = node.getBoundingClientRect();
      out.push({
        text,
        tag: node.tagName.toLowerCase(),
        cls: node.className.toString().slice(0, 30),
        decoration: `${st.textDecorationLine} ${st.borderBottomWidth} ${st.borderBottomStyle}`,
        rect: [Math.round(r.x), Math.round(r.y), Math.round(r.width), Math.round(r.height)],
      });
    }
  }
  return out.slice(0, 10);
});
console.log(JSON.stringify(info, null, 2));
await b.close();
