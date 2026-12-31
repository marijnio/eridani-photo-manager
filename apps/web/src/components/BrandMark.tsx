import { useId } from 'react';

interface BrandMarkProps {
  size?: number;
  className?: string;
}

export function BrandMark({ size = 20, className }: BrandMarkProps) {
  const uid = useId();
  const sapphireId = `${uid}-sapphire`;
  const starId = `${uid}-star`;
  const glowId = `${uid}-glow`;

  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 128 128"
      width={size}
      height={size}
      fill="none"
      className={className}
      aria-hidden="true"
    >
      <defs>
        <linearGradient id={sapphireId} x1="20" y1="18" x2="108" y2="112" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#E2EEFF" />
          <stop offset="48%" stopColor="#6BA8FF" />
          <stop offset="100%" stopColor="#3B6DD9" />
        </linearGradient>
        <linearGradient id={starId} x1="81" y1="11" x2="115" y2="45" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#FFFFFF" />
          <stop offset="55%" stopColor="#B9D7FF" />
          <stop offset="100%" stopColor="#6BA8FF" />
        </linearGradient>
        <radialGradient id={glowId} cx="98" cy="28" r="30" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#93C5FD" stopOpacity="0.42" />
          <stop offset="100%" stopColor="#4F8FF7" stopOpacity="0" />
        </radialGradient>
      </defs>
      <circle cx="98" cy="28" r="30" fill={`url(#${glowId})`} />
      <path
        d="M 98 28 H 42 C 30 28 24 35 28 46 L 34 62"
        stroke={`url(#${sapphireId})`}
        strokeWidth="8.5"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        d="M 34 62 H 84"
        stroke={`url(#${sapphireId})`}
        strokeWidth="8.5"
        strokeLinecap="round"
      />
      <path
        d="M 34 62 L 28 80 C 24 91 31 100 44 100 H 98"
        stroke={`url(#${sapphireId})`}
        strokeWidth="8.5"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        d="M 98 28 L 42 28 L 34 62 L 84 62 M 34 62 L 44 100 L 98 100"
        stroke="#FFFFFF"
        strokeOpacity="0.38"
        strokeWidth="1.8"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <circle cx="42" cy="28" r="5" fill="#F0F7FF" stroke="#3B6DD9" strokeWidth="2" />
      <circle cx="34" cy="62" r="5.5" fill="#F0F7FF" stroke="#3B6DD9" strokeWidth="2" />
      <circle cx="84" cy="62" r="4.8" fill="#F0F7FF" stroke="#3B6DD9" strokeWidth="2" />
      <circle cx="44" cy="100" r="5" fill="#F0F7FF" stroke="#3B6DD9" strokeWidth="2" />
      <circle cx="98" cy="100" r="5.2" fill="#F0F7FF" stroke="#3B6DD9" strokeWidth="2" />
      <path
        d="M 98 11 C 99.4 26.6, 99.4 26.6, 115 28 C 99.4 29.4, 99.4 29.4, 98 45 C 96.6 29.4, 96.6 29.4, 81 28 C 96.6 26.6, 96.6 26.6, 98 11 Z"
        fill={`url(#${starId})`}
      />
      <circle cx="98" cy="28" r="2.8" fill="#FFFFFF" />
    </svg>
  );
}
