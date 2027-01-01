(function (needle, step, restart) {
  needle = needle.toLowerCase();
  let state = window.__ferriteFind;
  if (!state || state.needle !== needle || restart) {
    const ranges = [];
    if (needle) {
      const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
      for (let node; (node = walker.nextNode()) && ranges.length < 1000; ) {
        const parent = node.parentElement;
        if (!parent || /^(SCRIPT|STYLE|NOSCRIPT|TEMPLATE)$/.test(parent.tagName)) continue;
        const text = node.data.toLowerCase();
        for (let at = -1; (at = text.indexOf(needle, at + 1)) >= 0; ) {
          if (parent.getClientRects().length) ranges.push([node, at]);
        }
      }
    }
    state = { needle, ranges, index: -1 };
    Object.defineProperty(window, "__ferriteFind", { value: state, configurable: true, writable: true });
    step = 1;
  }
  const count = state.ranges.length;
  const selection = getSelection();
  selection.removeAllRanges();
  if (!count) return needle ? "No matches" : "";
  state.index = (state.index + step + count) % count;
  const [node, at] = state.ranges[state.index];
  if (!node.isConnected || at + needle.length > node.length) {
    window.__ferriteFind = null;
    return "Page changed, search again";
  }
  const range = document.createRange();
  range.setStart(node, at);
  range.setEnd(node, at + needle.length);
  selection.addRange(range);
  node.parentElement.scrollIntoView({ block: "center" });
  return state.index + 1 + " of " + count;
})
