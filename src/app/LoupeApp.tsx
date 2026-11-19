// Route #/loupe: the magnifier next to the cursor while a point is being picked (168×196, transparent,
// click-through). Draws the 17×17 pixels around the cursor nine times larger, with the coordinates.

import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { loupeFrameToImageData, onLoupeFrame } from '../lib/ipc';
import { useAppearance } from './appearance';
import { useLanguageSync } from './effects';

export function LoupeApp() {
  useAppearance();
  useLanguageSync(false);
  const { t } = useTranslation();
  const canvas = useRef<HTMLCanvasElement>(null);
  const [pos, setPos] = useState<{ x: number; y: number } | null>(null);

  useEffect(() => {
    document.documentElement.classList.add('is-loupe');
    return onLoupeFrame((frame) => {
      const ctx = canvas.current?.getContext('2d');
      if (ctx) {
        if (ctx.canvas.width !== frame.width) ctx.canvas.width = frame.width;
        if (ctx.canvas.height !== frame.height) ctx.canvas.height = frame.height;
        ctx.putImageData(loupeFrameToImageData(frame), 0, 0);
      }
      setPos({ x: frame.x, y: frame.y });
    });
  }, []);

  return (
    <div className="loupe" aria-hidden="true">
      <div className="loupe-lens">
        <canvas ref={canvas} width={17} height={17} />
        <span className="loupe-cross" />
      </div>
      <span className="loupe-xy mono">{pos ? `X ${pos.x}  Y ${pos.y}` : 'X —  Y —'}</span>
      <span className="loupe-hint">{t('loupe.hint')}</span>
    </div>
  );
}
