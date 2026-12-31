import { useId } from 'react';

interface BrandMarkProps {
  size?: number;
  className?: string;
}

export function BrandMark({ size = 20, className }: BrandMarkProps) {
  const uid = useId();
  const brassId = `${uid}-brass`;
  const lineId = `${uid}-line`;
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
        <linearGradient id={brassId} x1="18" y1="16" x2="110" y2="112" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#F8DFA0" />
          <stop offset="50%" stopColor="#E4B263" />
          <stop offset="100%" stopColor="#B5762C" />
        </linearGradient>
        <linearGradient id={lineId} x1="94" y1="30" x2="36" y2="96" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#8FB8E8" stopOpacity="0.78" />
          <stop offset="48%" stopColor="#E4B263" stopOpacity="0.9" />
          <stop offset="100%" stopColor="#F8DFA0" stopOpacity="1" />
        </linearGradient>
        <radialGradient id={glowId} cx="38" cy="88" r="28" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#F8DFA0" stopOpacity="0.45" />
          <stop offset="100%" stopColor="#E4B263" stopOpacity="0" />
        </radialGradient>
      </defs>
      <circle cx="38" cy="88" r="28" fill={`url(#${glowId})`} />
      <circle
        cx="64"
        cy="64"
        r="41"
        stroke={`url(#${brassId})`}
        strokeOpacity="0.18"
        strokeWidth="1.5"
        strokeDasharray="4 6"
      />
      <path
        d="M 12 32 V 22 Q 12 12 22 12 H 32"
        stroke={`url(#${brassId})`}
        strokeWidth="4"
        strokeLinecap="round"
        strokeLinejoin="round"
        strokeOpacity="0.92"
      />
      <path
        d="M 96 12 H 106 Q 116 12 116 22 V 32"
        stroke={`url(#${brassId})`}
        strokeWidth="4"
        strokeLinecap="round"
        strokeLinejoin="round"
        strokeOpacity="0.92"
      />
      <path
        d="M 116 96 V 106 Q 116 116 106 116 H 96"
        stroke={`url(#${brassId})`}
        strokeWidth="4"
        strokeLinecap="round"
        strokeLinejoin="round"
        strokeOpacity="0.92"
      />
      <path
        d="M 32 116 H 22 Q 12 116 12 106 V 96"
        stroke={`url(#${brassId})`}
        strokeWidth="4"
        strokeLinecap="round"
        strokeLinejoin="round"
        strokeOpacity="0.92"
      />
      <line x1="64" y1="12" x2="64" y2="17" stroke={`url(#${brassId})`} strokeWidth="2" strokeLinecap="round" strokeOpacity="0.5" />
      <line x1="64" y1="111" x2="64" y2="116" stroke={`url(#${brassId})`} strokeWidth="2" strokeLinecap="round" strokeOpacity="0.5" />
      <line x1="12" y1="64" x2="17" y2="64" stroke={`url(#${brassId})`} strokeWidth="2" strokeLinecap="round" strokeOpacity="0.5" />
      <line x1="111" y1="64" x2="116" y2="64" stroke={`url(#${brassId})`} strokeWidth="2" strokeLinecap="round" strokeOpacity="0.5" />
      <path
        d="M 90 36 L 76 47 L 82 61 L 59 64 L 64 81 L 38 88"
        stroke={`url(#${lineId})`}
        strokeWidth="3"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <circle cx="90" cy="36" r="3.4" fill="#CFE4FF" />
      <circle cx="76" cy="47" r="2.7" fill="#F6D794" />
      <circle cx="82" cy="61" r="4.1" fill="#F8DFA0" />
      <circle cx="59" cy="64" r="3.2" fill="#CFE4FF" />
      <circle cx="64" cy="81" r="2.9" fill="#E4B263" />
      <path
        d="M 38 72 C 39.29 86.71, 39.29 86.71, 54 88 C 39.29 89.29, 39.29 89.29, 38 104 C 36.71 89.29, 36.71 89.29, 22 88 C 36.71 86.71, 36.71 86.71, 38 72 Z"
        fill={`url(#${brassId})`}
      />
      <circle cx="38" cy="88" r="2.8" fill="#FFFDF7" />
    </svg>
  );
}
