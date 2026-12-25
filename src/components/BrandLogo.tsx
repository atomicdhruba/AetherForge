import { useId } from "react";

interface BrandLogoProps {
  size?: number;
  className?: string;
}

export function BrandLogo({ size = 28, className = "" }: BrandLogoProps) {
  const uid = useId().replace(/[^a-zA-Z0-9_-]/g, "");
  const bgId = `af-cc-bg-${uid}`;
  const rimId = `af-cc-rim-${uid}`;
  const platLId = `af-cc-plat-l-${uid}`;
  const platDId = `af-cc-plat-d-${uid}`;
  const goldAId = `af-cc-gold-a-${uid}`;
  const goldBId = `af-cc-gold-b-${uid}`;

  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 64 64"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      className={`shrink-0 ${className}`}
      aria-label="AetherForge"
      role="img"
    >
      <defs>
        <linearGradient id={bgId} x1="32" y1="2" x2="32" y2="62" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#16181D" />
          <stop offset="100%" stopColor="#090A0D" />
        </linearGradient>
        <linearGradient id={rimId} x1="32" y1="2" x2="32" y2="62" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#FFFFFF" stopOpacity="0.18" />
          <stop offset="55%" stopColor="#FFFFFF" stopOpacity="0.06" />
          <stop offset="100%" stopColor="#FFFFFF" stopOpacity="0.04" />
        </linearGradient>
        <linearGradient id={platLId} x1="12" y1="18" x2="32" y2="48" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#F8FAFC" />
          <stop offset="100%" stopColor="#94A3B8" />
        </linearGradient>
        <linearGradient id={platDId} x1="32" y1="12" x2="52" y2="38" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#CBD5E1" />
          <stop offset="100%" stopColor="#475569" />
        </linearGradient>
        <linearGradient id={goldAId} x1="18" y1="22" x2="48" y2="50" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#FDE68A" />
          <stop offset="55%" stopColor="#D97706" />
          <stop offset="100%" stopColor="#92400E" />
        </linearGradient>
        <linearGradient id={goldBId} x1="22" y1="14" x2="46" y2="36" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#FEF3C7" />
          <stop offset="100%" stopColor="#F59E0B" />
        </linearGradient>
      </defs>

      <rect x="2" y="2" width="60" height="60" rx="15" fill={`url(#${bgId})`} />
      <rect
        x="2.6"
        y="2.6"
        width="58.8"
        height="58.8"
        rx="14.4"
        stroke={`url(#${rimId})`}
        strokeWidth="1.2"
      />

      <path
        d="M32 9L52 20.5V43.5L32 55L12 43.5V20.5L32 9Z"
        stroke="#FFFFFF"
        strokeOpacity="0.14"
        strokeWidth="1.5"
      />

      <path
        d="M32 13L48 22.2L40.5 26.6L32 21.7L23.5 26.6L16 22.2L32 13Z"
        fill={`url(#${platLId})`}
      />
      <path d="M48 22.2V41.8L40.5 46.2V26.6L48 22.2Z" fill={`url(#${platDId})`} />
      <path
        d="M16 22.2L23.5 26.6V39.4L32 44.3V51L16 41.8V22.2Z"
        fill={`url(#${goldAId})`}
      />
      <path
        d="M32 25.5L39.5 29.8V38.5L32 42.8L24.5 38.5V29.8L32 25.5Z"
        fill={`url(#${goldBId})`}
      />
      <path d="M32 25.5L39.5 29.8V38.5L32 42.8V25.5Z" fill="#000000" fillOpacity="0.22" />
      <path d="M32 44.3L40.5 39.4V46.2L32 51V44.3Z" fill={`url(#${platLId})`} />
    </svg>
  );
}
