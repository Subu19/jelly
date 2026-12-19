// Renders the mockups in a plain browser: fills {{holes}}, <sc-for> and <sc-if> once.
class DCLogic { constructor() { this.props = {}; this.state = {}; } }
addEventListener('DOMContentLoaded', () => {
  const src = document.querySelector('script[data-dc-script]').textContent;
  const vals = new Function('DCLogic', src + '; return new Component().renderVals();')(DCLogic);
  const get = (path, scope) => path.trim().split('.').reduce((o, k) => (o == null ? o : o[k]), scope);
  const fill = (text, scope) => text.replace(/\{\{([^}]+)\}\}/g, (_, p) => { const v = get(p, scope); return v === true ? 'true' : v ?? ''; });
  const render = (node, scope) => {
    for (const el of [...node.children]) {
      if (el.tagName === 'SC-FOR') {
        const list = get(el.getAttribute('list').replace(/[{}]/g, ''), scope) || [];
        const as = el.getAttribute('as');
        const html = el.innerHTML;
        const out = list.map((item, i) => { const t = document.createElement('template'); t.innerHTML = html; const s = { ...scope, [as]: item, $index: i }; const w = document.createElement('div'); w.append(t.content); render(w, s); fillAll(w, s); return w.innerHTML; }).join('');
        el.outerHTML = out;
      } else if (el.tagName === 'SC-IF') {
        if (get(el.getAttribute('value').replace(/[{}]/g, ''), scope)) { render(el, scope); el.replaceWith(...el.childNodes); } else el.remove();
      } else render(el, scope);
    }
  };
  const fillAll = (root, scope) => {
    const walk = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT);
    for (let n = walk.currentNode; n; n = walk.nextNode()) {
      if (n.nodeType === 3) { if (n.nodeValue.includes('{{')) n.nodeValue = fill(n.nodeValue, scope); }
      else for (const a of [...n.attributes]) if (a.value.includes('{{')) a.value = fill(a.value, scope);
    }
  };
  const root = document.querySelector('x-dc');
  for (const h of root.querySelectorAll('helmet')) document.head.append(...h.childNodes), h.remove();
  render(root, vals); fillAll(root, vals);
});
