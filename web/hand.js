// The class of the hand of the operator under the last row of the Learn area (M49, T49.17; the program's `learn_ui::hand_text`). The data come from
// the session (`WebSession.take_hand`, `cw_lang::hand`): `{channel, class: 'even' | 'manual', dot_cv, dots}` or `null`. The line names a class in
// a neutral word and the variation of the dots in per cent; it says nothing of what the station sends.

/** The line for `data` (`class` 'even' or 'manual'; `dot_cv` as a fraction); `t` translates. */
export function handText(data, t) {
  const pct = String(Math.round(data.dot_cv * 100));
  return t(data.class === 'manual' ? 'learn_hand_manual_line' : 'learn_hand_even_line', pct);
}

export class HandView {
  /** `el` shows the line; `t` translates. */
  constructor(el, t) {
    this.el = el;
    this.t = t;
    this.data = null;
  }

  /** The newest class or null to take it away. */
  setData(data) {
    this.data = data;
    this.el.hidden = !data;
    this.render();
  }

  /** Writes the line in the language in force. */
  render() {
    this.el.textContent = this.data ? handText(this.data, this.t) : '';
  }
}
