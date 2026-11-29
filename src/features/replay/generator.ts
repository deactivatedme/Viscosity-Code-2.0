import { markPaths, markStrokeWidth, markViewBox } from "../../design/AppMark";
import type { AgentEventEntry } from "../../protocol/generated/AgentEventEntry";
import { redactLikelySecrets } from "../share/privateText";

export interface Replay {
  title: string;
  agent: string;
  model: string | null;
  date: string;
  events: AgentEventEntry[];
}

export function escapeJson(value: unknown) {
  return JSON.stringify(value).replace(
    /[<>&\u2028\u2029]/g,
    (character) =>
      "\\u" + character.charCodeAt(0).toString(16).padStart(4, "0"),
  );
}

function redactedData(value: unknown): { data: unknown; count: number } {
  let count = 0;
  function visit(item: unknown): unknown {
    if (typeof item === "string") {
      const result = redactLikelySecrets(item);
      count += result.count;
      return result.value;
    }
    if (Array.isArray(item)) return item.map(visit);
    if (item && typeof item === "object")
      return Object.fromEntries(
        Object.entries(item).map(([key, value]) => [visit(key), visit(value)]),
      );
    return item;
  }
  return { data: visit(value), count };
}

const player = String.raw`
"use strict";
const data = JSON.parse(document.getElementById("replay-data").textContent);
const entries = data.events;
const byId = id => document.getElementById(id);
const title = byId("title"), summary = byId("summary"), timeline = byId("timeline");
const content = byId("conversation"), position = byId("position"), play = byId("play"), speed = byId("speed");
const add = (parent, tag, text, className) => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text !== undefined) element.textContent = text;
  parent.appendChild(element);
  return element;
};
title.textContent = data.title;
document.title = data.title + " · Viscosity Replay";
const turns = entries.filter(({event}) => event.type === "userMessage").length;
const usage = entries.filter(({event}) => event.type === "usage").map(({event}) => event);
const sum = name => {
  const values = usage.map(event => event[name]).filter(Number.isFinite);
  return values.length ? values.reduce((a,b)=>a+b,0) : null;
};
const meta = [data.agent, data.model, data.date, turns + (turns === 1 ? " turn" : " turns")].filter(Boolean);
for (const [field,label] of [["inputTokens","input tokens"],["outputTokens","output tokens"],["cacheReadTokens","cached input"],["cacheWriteTokens","cache writes"]]) {
  const amount = sum(field);
  if (amount !== null) meta.push(amount.toLocaleString() + " " + label);
}
summary.textContent = meta.join(" · ");
timeline.max = entries.length;
timeline.value = 0;
const writeMessage = (body, text) => {
  const parts = (text || "").split(/\x60{3}[^\n]*\n([\s\S]*?)\x60{3}/g);
  parts.forEach((part,index) => { if (part) add(body,index % 2 ? "pre" : "div",part,index % 2 ? "code" : "message"); });
};
const toolDetails = (parent,name) => {
  const card = add(parent,"details");
  card.open = true;
  add(card,"summary",name);
  return card;
};
function render() {
  const visible = Number(timeline.value);
  position.textContent = visible + " / " + entries.length;
  content.replaceChildren();
  const tools = new Map();
  for (const {event} of entries.slice(0,visible)) {
    switch(event.type) {
      case "userMessage":
      case "assistantMessage": {
        const section = add(content,"section");
        add(section,"h2",event.type === "userMessage" ? "You" : "Assistant");
        writeMessage(section,event.text);
        break;
      }
      case "toolStarted": {
        const card = toolDetails(content,[event.name,event.title].filter(Boolean).join(" · "));
        tools.set(event.toolCallId,card);
        add(card,"pre",JSON.stringify(event.input,null,2),"code");
        break;
      }
      case "toolFinished": {
        const card = tools.get(event.toolCallId) || toolDetails(content,"Tool result");
        add(card,"p",event.status);
        if(event.output) add(card,"pre",event.output,"code");
        for(const change of event.fileChanges || []) {
          add(card,"p",change.path + " · " + change.kind);
          if(!change.patch) continue;
          const diff = add(card,"pre",undefined,"diff");
          for(const line of change.patch.split("\n")) {
            const style = line.startsWith("+") ? "added" : line.startsWith("-") ? "removed" : "";
            add(diff,"span",line+"\n",style);
          }
        }
        break;
      }
      case "permissionRequested":
        add(content,"p","Permission requested · "+event.toolName+" · "+event.title);
        break;
      case "permissionResolved":
        add(content,"p","Permission · "+event.decision);
        break;
      case "error":
        add(content,"p","Error · "+event.message);
        break;
    }
  }
}
let timer;
function stop() {
  clearTimeout(timer);
  timer=undefined;
  play.textContent="Play";
}
function next() {
  const index=Number(timeline.value);
  if(index>=entries.length){stop();return;}
  const previous=index>0?Date.parse(entries[index-1].ts):Date.parse(entries[index].ts);
  const current=Date.parse(entries[index].ts);
  const delay=Math.min(2000,Math.max(0,current-previous)||0)/Number(speed.value);
  timer=setTimeout(()=>{
    timeline.value=index+1;
    render();
    next();
  },delay);
}
timeline.addEventListener("input",()=>{stop();render();});
play.addEventListener("click",()=>{
  if(timer!==undefined){stop();return;}
  if(Number(timeline.value)>=entries.length)timeline.value=0;
  render();
  play.textContent="Pause";
  next();
});
speed.addEventListener("change",()=>{if(timer!==undefined){clearTimeout(timer);next();}});
render();
`;

const css = `
:root{color-scheme:light dark;--bg:#fff;--panel:#f2f2f2;--fg:#141414;--line:#ccc;--added:#e4f2e8;--removed:#fae7e7}
@media(prefers-color-scheme:dark){:root{--bg:#141414;--panel:#202020;--fg:#eee;--line:#444;--added:#223428;--removed:#382525}}
body{font:16px system-ui,sans-serif;max-width:960px;margin:0 auto;padding:2rem;color:var(--fg);background:var(--bg)}
header{border-bottom:1px solid var(--line);padding-bottom:1rem}
h1{font-size:1.8rem} h2{font-size:1rem} section,details{padding:.8rem;margin:1rem 0;border:1px solid var(--line);border-radius:4px}
.controls{display:flex;gap:.8rem;align-items:center;flex-wrap:wrap;margin-top:1rem}
input[type=range]{flex:1;min-width:160px}
.message,pre{white-space:pre-wrap;overflow-wrap:anywhere}
pre{font:14px ui-monospace,monospace;background:var(--panel);padding:.65rem;line-height:1.45}
.diff span{display:block}.added{background:var(--added)}.removed{background:var(--removed)}
`;

export function generateReplay(replay: Replay, redact = true) {
  const { data, count } = redact
    ? redactedData(replay)
    : { data: replay, count: 0 };
  const html = `<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data:">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Viscosity Session Replay</title><style>${css}</style></head>
<body><header><svg aria-hidden="true" width="32" height="32" viewBox="${markViewBox}">${markPaths.map(({ d, opacity }) => `<path d="${d}" fill="currentColor" fill-opacity="${opacity}" stroke="currentColor" stroke-opacity="${opacity}" stroke-width="${markStrokeWidth}" stroke-linejoin="round"/>`).join("")}</svg><h1 id="title"></h1><p id="summary"></p></header>
<div class="controls"><button type="button" id="play">Play</button><label>Speed <select id="speed"><option value="1">1×</option><option value="2">2×</option><option value="4">4×</option></select></label>
<input type="range" id="timeline" aria-label="Timeline" min="0" step="1" value="0"><output id="position" for="timeline"></output></div>
<main id="conversation"></main>
<script type="application/json" id="replay-data">${escapeJson(data)}</script><script>${player}</script></body></html>`;
  return { html, redactions: count };
}
