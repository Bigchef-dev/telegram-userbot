export const OPTION_STATUS = {
  EN_ATTENTE: 'EN_ATTENTE',
  SCHEDULED: 'SCHEDULED',
  EN_COURS: 'EN_COURS',
  FERME: 'FERME',
} as const;

export type OptionStatus = (typeof OPTION_STATUS)[keyof typeof OPTION_STATUS];

export const OPTION_STATUSES: OptionStatus[] = [
  OPTION_STATUS.EN_ATTENTE,
  OPTION_STATUS.SCHEDULED,
  OPTION_STATUS.EN_COURS,
  OPTION_STATUS.FERME,
];

const ALIASES: Record<string, OptionStatus> = {
  en_attente: OPTION_STATUS.EN_ATTENTE,
  attente: OPTION_STATUS.EN_ATTENTE,
  pending: OPTION_STATUS.EN_ATTENTE,
  scheduled: OPTION_STATUS.SCHEDULED,
  planifie: OPTION_STATUS.SCHEDULED,
  planifié: OPTION_STATUS.SCHEDULED,
  en_cours: OPTION_STATUS.EN_COURS,
  'en-cours': OPTION_STATUS.EN_COURS,
  encours: OPTION_STATUS.EN_COURS,
  cours: OPTION_STATUS.EN_COURS,
  running: OPTION_STATUS.EN_COURS,
  ferme: OPTION_STATUS.FERME,
  fermé: OPTION_STATUS.FERME,
  closed: OPTION_STATUS.FERME,
  done: OPTION_STATUS.FERME,
};

export function parseOptionStatus(input?: string | null): OptionStatus | null {
  if (!input) return null;
  const key = input.trim().toLowerCase();
  return ALIASES[key] ?? null;
}

export function optionStatusLabel(status?: string | null): OptionStatus {
  return (OPTION_STATUSES as string[]).includes(status ?? '')
    ? (status as OptionStatus)
    : OPTION_STATUS.EN_ATTENTE;
}
