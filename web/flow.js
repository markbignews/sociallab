// 复盘课的分支流程图：每节课一列，最后一列是结局。
// 格子：我走过（暖色）/ 全班有人走过（实线）/ 没人走过（虚线、淡）。
// 连线：我的路（粗、暖色）/ 全班走过的路（中）/ 走得通但没人走的路（细虚线）。
(function () {
  const css = `
  .flow { position:relative; overflow-x:auto; padding:6px 2px 14px; }
  .flow .cols { position:relative; display:flex; gap:56px; min-width:max-content; z-index:1; }
  .flow .col { display:flex; flex-direction:column; gap:12px; width:170px; justify-content:flex-start; }
  .flow .ct { font-size:13px; color:var(--muted); text-align:center; margin-bottom:2px; }
  .flow .cell { background:var(--panel); border:1.5px dashed var(--line); border-radius:10px; padding:8px 10px; font-size:14px; line-height:1.45; color:var(--muted); }
  .flow .cell.class { border-style:solid; border-color:#cdbca4; color:var(--ink); }
  .flow .cell.mine { border:2px solid var(--accent); background:var(--accent-soft); color:var(--ink); font-weight:600; cursor:pointer; box-shadow:0 2px 8px rgba(192,112,58,.15); }
  .flow .cell .tag { display:block; font-size:12px; font-weight:400; color:var(--muted); margin-top:2px; }
  .flow svg { position:absolute; left:0; top:0; pointer-events:none; z-index:0; overflow:visible; }
  .flow path { fill:none; }
  .flow path.p { stroke:#ddd0bd; stroke-width:1.5; stroke-dasharray:4 4; }
  .flow path.c { stroke:#c4b096; stroke-width:2.5; }
  .flow path.m { stroke:var(--accent); stroke-width:4; stroke-linecap:round; }
  .flow path.m.draw { animation:flowdraw 1.6s ease-out forwards; }
  @keyframes flowdraw { from { stroke-dashoffset:var(--len); } to { stroke-dashoffset:0; } }
  .flow-legend { display:flex; gap:18px; flex-wrap:wrap; font-size:13px; color:var(--muted); margin:4px 0 10px; }
  .flow-legend i { display:inline-block; width:26px; height:0; vertical-align:middle; margin-right:6px; border-top:4px solid var(--accent); border-radius:2px; }
  .flow-legend i.c { border-top:2.5px solid #c4b096; }
  .flow-legend i.p { border-top:1.5px dashed #cdbca4; }
  .flow-recap { margin-top:6px; padding:10px 14px; background:var(--accent-soft); border-radius:10px; font-size:15px; line-height:1.6; display:none; }`;
  const st = document.createElement('style'); st.textContent = css; document.head.appendChild(st);

  // opts.mine：是否有“我的路”（学生端）
  window.renderFlow = function (box, flow, opts = {}) {
    const mine = opts.mine !== false;
    const legend = `<div class="flow-legend">${mine ? '<span><i></i>你走的路</span>' : ''}${flow.class_shown ? '<span><i class="c"></i>全班有人走过</span>' : ''}<span><i class="p"></i>走得通，但${flow.class_shown ? '没人' : '你没'}走</span></div>`;
    box.innerHTML = legend + `<div class="flow"><svg></svg><div class="cols">${flow.columns.map(c => `<div class="col"><div class="ct">${esc(c.title)}</div>${c.items.map(it => {
      const cls = it.mine && mine ? 'mine' : it.class ? 'class' : '';
      const tag = !it.mine && flow.class_shown && !it.class ? '<span class="tag">没人走到</span>' : '';
      return `<div class="cell ${cls}" data-k="${esc(it.key)}" ${it.recap ? `data-recap="${esc(it.recap)}"` : ''}>${esc(it.label)}${tag}</div>`;
    }).join('')}</div>`).join('')}</div></div>` + (mine ? '<div class="flow-recap"></div>' : '');
    const wrap = box.querySelector('.flow'), svg = wrap.querySelector('svg'), recap = box.querySelector('.flow-recap');
    box.querySelectorAll('.cell[data-recap]').forEach(c => c.onclick = () => { recap.textContent = c.dataset.recap; recap.style.display = 'block'; });
    const draw = (animate) => {
      const base = wrap.querySelector('.cols').getBoundingClientRect();
      svg.setAttribute('width', base.width); svg.setAttribute('height', base.height);
      const at = k => { const el = wrap.querySelector(`.cell[data-k="${CSS.escape(k)}"]`); if (!el) return null; const r = el.getBoundingClientRect(); return { x1: r.right - base.left, x0: r.left - base.left, y: r.top - base.top + r.height / 2 }; };
      const order = e => (e.mine && mine) ? 2 : e.class ? 1 : 0;
      svg.innerHTML = [...flow.edges].sort((a, b) => order(a) - order(b)).map(e => {
        const a = at(e.from), b = at(e.to); if (!a || !b) return '';
        const mx = (a.x1 + b.x0) / 2;
        const cls = (e.mine && mine) ? 'm' : e.class ? 'c' : 'p';
        return `<path class="${cls}" d="M${a.x1},${a.y} C${mx},${a.y} ${mx},${b.y} ${b.x0},${b.y}"/>`;
      }).join('');
      if (animate) svg.querySelectorAll('path.m').forEach((p, i) => {
        const len = p.getTotalLength(); p.style.strokeDasharray = len; p.style.setProperty('--len', len); p.style.strokeDashoffset = len;
        p.style.animationDelay = (i * 0.5) + 's'; p.classList.add('draw');
      });
    };
    requestAnimationFrame(() => draw(true));
    if (box._flowResize) removeEventListener('resize', box._flowResize);
    box._flowResize = () => draw(false); addEventListener('resize', box._flowResize);
  };
})();
