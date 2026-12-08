"use strict";
const A = "/_mdv/";
const loaded = {};
const load = (f) => loaded[f] ??= new Promise((ok, err) => {
  const s = document.createElement("script");
  s.src = A + f; s.onload = ok; s.onerror = err;
  document.head.append(s);
});
const doc = document.getElementById("doc");
const send = (m) => window.ipc.postMessage(m);
const v = (n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim();

async function math() {
  const els = doc.querySelectorAll("[data-math-style]");
  if (!els.length) return;
  await load("katex.js");
  for (const el of els) {
    // ponytail: MathML output (native in WebKit) avoids shipping KaTeX fonts/CSS; switch to "html" if glyphs look off.
    katex.render(el.textContent, el, {
      displayMode: el.dataset.mathStyle === "display", output: "mathml", throwOnError: false,
    });
  }
}

// Diagrams render with the theme's colours; `all` forces re-render (theme change), else unchanged ones are reused.
let rendering = Promise.resolve();
const diagrams = (all) => (rendering = rendering.then(() => renderDiagrams(all)));
async function renderDiagrams(all) {
  const els = [...doc.querySelectorAll("pre.mermaid:not([data-processed])")];
  if (all) els.push(...doc.querySelectorAll("pre.mermaid[data-processed]"));
  if (!els.length) return;
  await load("mermaid.js");
  const dark = v("color-scheme") === "dark";
  mermaid.initialize({
    startOnLoad: false, securityLevel: "strict", theme: "base", darkMode: dark,
    fontFamily: getComputedStyle(document.body).fontFamily,
    themeVariables: {
      darkMode: dark, background: v("--b00"), fontSize: "15px",
      primaryColor: v("--b01"), primaryTextColor: v("--b05"), primaryBorderColor: v("--b0D"),
      secondaryColor: v("--b02"), tertiaryColor: v("--b01"),
      lineColor: v("--b04"), textColor: v("--b05"), noteBkgColor: v("--b02"), noteTextColor: v("--b05"),
      mainBkg: v("--b01"), nodeBorder: v("--b0D"), clusterBkg: v("--b00"), clusterBorder: v("--b03"),
      titleColor: v("--b0D"), edgeLabelBackground: v("--b00"),
      actorBkg: v("--b01"), actorBorder: v("--b0D"), actorTextColor: v("--b05"), signalColor: v("--b05"),
      pie1: v("--b0D"), pie2: v("--b0B"), pie3: v("--b0E"), pie4: v("--b0A"), pie5: v("--b08"), pie6: v("--b0C"),
    },
  });
  for (const el of els) {
    el.dataset.src ??= el.textContent; // keep source so theme switches can re-render
    el.removeAttribute("data-processed");
    el.textContent = el.dataset.src;
  }
  const y = scrollY; // mermaid's measuring pass scrolls the page; undo that unless the user scrolled meanwhile
  let user = false;
  const mark = () => (user = true);
  addEventListener("wheel", mark, { once: true }); addEventListener("keydown", mark, { once: true });
  try { await mermaid.run({ nodes: els }); } catch (e) { console.error(e); }
  removeEventListener("wheel", mark); removeEventListener("keydown", mark);
  if (!user) scrollTo(0, y);
}

// Math and diagrams wait for the first frame: parsing katex/mermaid.js would otherwise hold back the text's paint.
const enhance = () => requestAnimationFrame(() => setTimeout(() => { math(); diagrams(false); }));

window.mdv = {
  update(html) {
    // Keep already-rendered diagrams whose source didn't change: mermaid is the slow part of a reload.
    const done = new Map([...doc.querySelectorAll("pre.mermaid[data-processed]")].map((e) => [e.dataset.src, e]));
    doc.innerHTML = html;
    for (const el of doc.querySelectorAll("pre.mermaid")) {
      const old = done.get(el.textContent);
      if (old) { el.replaceWith(old); done.delete(el.textContent); }
    }
    enhance();
  },
  theme(css) { document.getElementById("theme").textContent = css; diagrams(true); },
};

// vim-ish keys; commands go to Rust, the same ones the menu bar sends
addEventListener("keydown", (e) => {
  if (e.ctrlKey || e.altKey || e.metaKey || e.target.closest?.("input,textarea,summary")) return;
  const h = innerHeight;
  const act = {
    j: () => scrollBy(0, 60), k: () => scrollBy(0, -60),
    d: () => scrollBy(0, h / 2), u: () => scrollBy(0, -h / 2),
    " ": () => scrollBy(0, (e.shiftKey ? -1 : 1) * h * 0.9),
    g: () => scrollTo(0, 0), G: () => scrollTo(0, document.body.scrollHeight),
    q: () => send("quit"), Escape: () => send("quit"),
    t: () => send("theme+"), T: () => send("theme-"), r: () => send("reload"),
    "+": () => send("zoom+"), "=": () => send("zoom+"), "-": () => send("zoom-"), "0": () => send("zoom0"),
  }[e.key];
  if (act) { e.preventDefault(); act(); }
});

enhance();

// Outline: thin rail of heading ticks; hover pops out the tree; `o` pins. Classes on <html> hold the state
// ("outline-right", "pinned"); Rust injects the saved ones and persists changes sent via ipc.
const nav = document.createElement("nav");
nav.id = "outline";
nav.innerHTML = '<div class="rail"></div><ol class="tree"></ol>';
document.body.append(nav);
const rail = nav.firstChild, tree = nav.lastChild;
let heads = [], active = -1;

function outline() {
  heads = [...doc.querySelectorAll("h1,h2,h3,h4,h5,h6")].filter((h) => h.id);
  nav.hidden = !heads.length;
  tree.replaceChildren(...heads.map((h, i) => {
    const li = document.createElement("li");
    li.className = "l" + h.tagName[1];
    li.textContent = h.textContent;
    li.onclick = () => go(i);
    return li;
  }));
  rail.replaceChildren(...heads.map((h, i) => {
    const t = document.createElement("i");
    t.className = "l" + h.tagName[1];
    t.onclick = () => go(i);
    return t;
  }));
  active = -1;
  place();
}
const go = (i) => scrollTo({ top: heads[i].getBoundingClientRect().top + scrollY - 16, behavior: "smooth" });
// Tick positions mirror the headings' place in the document; recomputed when layout changes (diagrams, images).
function place() {
  const H = document.documentElement.scrollHeight || 1;
  heads.forEach((h, i) => (rail.children[i].style.top = `${((h.getBoundingClientRect().top + scrollY) / H) * 100}%`));
  spy();
}
function spy() {
  let i = heads.length - 1;
  while (i > 0 && heads[i].getBoundingClientRect().top > 80) i--;
  if (i === active || !heads.length) return;
  rail.children[active]?.classList.remove("on"); tree.children[active]?.classList.remove("on");
  active = i;
  rail.children[i].classList.add("on"); tree.children[i].classList.add("on");
  // Keep the active entry visible inside the tree (scrollIntoView would scroll the page too).
  const li = tree.children[i];
  if (li.offsetTop < tree.scrollTop) tree.scrollTop = li.offsetTop;
  else if (li.offsetTop + li.offsetHeight > tree.scrollTop + tree.clientHeight) tree.scrollTop = li.offsetTop + li.offsetHeight - tree.clientHeight;
}
let spyQueued = false;
addEventListener("scroll", () => {
  if (!spyQueued) { spyQueued = true; requestAnimationFrame(() => { spyQueued = false; spy(); }); }
}, { passive: true });
new ResizeObserver(place).observe(doc);

const root = document.documentElement.classList;
mdv.outline = (what) => {
  root.toggle(what === "side" ? "outline-right" : "pinned");
  send("outline=" + document.documentElement.className);
};
// Warm spare window: become the document without navigating (URL first, so relative images resolve).
mdv.show = (url, html) => {
  history.replaceState(null, "", url);
  mdv.update(html);
  scrollTo(0, 0);
  requestAnimationFrame(() => requestAnimationFrame(() => send("painted")));
};
const update = mdv.update;
mdv.update = (html) => { update(html); outline(); };
addEventListener("keydown", (e) => {
  if (e.key === "o" && !e.ctrlKey && !e.altKey && !e.metaKey) mdv.outline("pin");
});
outline();
