import { useEffect } from 'react';

/**
 * 全局即时悬停提示：接管所有带 title 的元素，鼠标一移上去/键盘聚焦就显示，
 * 不用等系统原生 title 的延迟；离开或滚动时收起并还原 title。
 */
export function useImmediateTooltip() {
  useEffect(() => {
    const tip = document.createElement('div');
    tip.className = 'global-tooltip';
    tip.setAttribute('role', 'tooltip');
    document.body.appendChild(tip);

    let active = null;
    const show = (el) => {
      const text = (el.getAttribute('title') || '').trim();
      if (!text) return;
      if (el.hasAttribute('title')) {
        el.dataset.tipTitle = el.getAttribute('title') || '';
        el.removeAttribute('title');
      }
      active = el;
      tip.textContent = text;
      tip.classList.add('show');
      const rect = el.getBoundingClientRect();
      const tw = tip.offsetWidth;
      const th = tip.offsetHeight;
      let left = rect.left + rect.width / 2 - tw / 2;
      left = Math.max(8, Math.min(left, window.innerWidth - tw - 8));
      let top = rect.bottom + 6;
      if (top + th > window.innerHeight - 8) top = Math.max(8, rect.top - th - 6);
      tip.style.left = `${left}px`;
      tip.style.top = `${top}px`;
    };
    const hide = () => {
      if (active) {
        if (active.isConnected && active.dataset.tipTitle != null && !active.hasAttribute('title')) {
          active.setAttribute('title', active.dataset.tipTitle);
        }
        delete active.dataset.tipTitle;
      }
      active = null;
      tip.classList.remove('show');
    };
    const findTip = (target) => (target instanceof Element ? target.closest('[title]') : null);
    const onOver = (e) => {
      const el = findTip(e.target);
      if (!el || el === active) return;
      hide();
      show(el);
    };
    const onOut = (e) => {
      if (!active) return;
      if (e.relatedTarget instanceof Node && active.contains(e.relatedTarget)) return;
      hide();
    };
    const onDown = () => hide();
    const onScroll = () => hide();

    document.addEventListener('mouseover', onOver, true);
    document.addEventListener('mouseout', onOut, true);
    document.addEventListener('focusin', onOver, true);
    document.addEventListener('focusout', onOut, true);
    document.addEventListener('pointerdown', onDown, true);
    window.addEventListener('scroll', onScroll, true);
    window.addEventListener('resize', onScroll);
    return () => {
      hide();
      document.removeEventListener('mouseover', onOver, true);
      document.removeEventListener('mouseout', onOut, true);
      document.removeEventListener('focusin', onOver, true);
      document.removeEventListener('focusout', onOut, true);
      document.removeEventListener('pointerdown', onDown, true);
      window.removeEventListener('scroll', onScroll, true);
      window.removeEventListener('resize', onScroll);
      tip.remove();
    };
  }, []);
}
