import puppeteer from "puppeteer";
const b = await puppeteer.launch({ headless: true, args: ["--no-sandbox", "--disable-gpu"] });
const p = await b.newPage();
await p.setViewport({ width: 1440, height: 900 });
await p.evaluateOnNewDocument(() => {
  localStorage.setItem("deepai-proxy.appearance", JSON.stringify({ theme: "midnight", accent: "blue", wallpaper: "theme", type: "default", motion: true }));
});
await p.goto("http://127.0.0.1:8788/", { waitUntil: "networkidle2" });
await p.waitForSelector(".app");
const info = await p.evaluate(() => {
  const imgs = [...document.querySelectorAll(".brand-mark img")];
  return imgs.map((img) => {
    const st = getComputedStyle(img);
    const r = img.getBoundingClientRect();
    return { src: img.getAttribute("src"), display: st.display, opacity: st.opacity, complete: img.complete, natural: [img.naturalWidth, img.naturalHeight], rect: [Math.round(r.x), Math.round(r.y), Math.round(r.width), Math.round(r.height)] };
  });
});
console.log(JSON.stringify(info, null, 2));
await b.close();
