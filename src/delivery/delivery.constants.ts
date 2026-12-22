export const DELIVERY_MODE = {
  IMMEDIATE: 'IMMEDIATE',
  SCHEDULED: 'SCHEDULED',
} as const;

export type DeliveryMode = (typeof DELIVERY_MODE)[keyof typeof DELIVERY_MODE];

export const DELIVERY_STATUS = {
  PENDING: 'PENDING',
  SCHEDULED: 'SCHEDULED',
  SENDING: 'SENDING',
  DONE: 'DONE',
  FAILED: 'FAILED',
  CANCELLED: 'CANCELLED',
  UNSUBSCRIBED: 'UNSUBSCRIBED',
  DONE_UNSUBSCRIBED: 'DONE_UNSUBSCRIBED',
} as const;

export type DeliveryStatus = (typeof DELIVERY_STATUS)[keyof typeof DELIVERY_STATUS];

export const SUBSCRIPTION_STATUS = {
  ACTIVE: 'ACTIVE',
  OPT_OUT: 'OPT_OUT',
  RESPONDED: 'RESPONDED',
  UNSUBSCRIBED: 'UNSUBSCRIBED',
} as const;

export type SubscriptionStatus = (typeof SUBSCRIPTION_STATUS)[keyof typeof SUBSCRIPTION_STATUS];

export const CAMPAIGN_RUN_STATUS = {
  RUNNING: 'RUNNING',
  COMPLETED: 'COMPLETED',
  STOPPED: 'STOPPED',
  FAILED: 'FAILED',
} as const;

export type CampaignRunStatus =
  (typeof CAMPAIGN_RUN_STATUS)[keyof typeof CAMPAIGN_RUN_STATUS];

export type DeliveryStatusLabel =
  | 'DONE'
  | 'SCHEDULED'
  | 'FAILED'
  | 'EN_COURS'
  | 'EN_ATTENTE'
  | 'UNSUBSCRIBED'
  | 'DONE_UNSUBSCRIBED'
  | 'ANNULÉ';

export const ACTIVE_DELIVERY_STATUSES: string[] = [
  DELIVERY_STATUS.PENDING,
  DELIVERY_STATUS.SCHEDULED,
  DELIVERY_STATUS.SENDING,
];

export const TERMINAL_DELIVERY_STATUSES: string[] = [
  DELIVERY_STATUS.DONE,
  DELIVERY_STATUS.FAILED,
  DELIVERY_STATUS.CANCELLED,
  DELIVERY_STATUS.UNSUBSCRIBED,
  DELIVERY_STATUS.DONE_UNSUBSCRIBED,
];

export const MAX_SEND_ATTEMPTS = 3;

// Telegram peut envoyer le message quelques secondes après l'échéance.
export const RECONCILE_GRACE_MS = 60_000;

// Un message natif toujours programmé après ce délai est considéré en échec.
export const SCHEDULED_TIMEOUT_MS = 24 * 60 * 60 * 1000;

// Une tâche PROCESSING plus ancienne que ce délai est considérée abandonnée.
export const STALE_PROCESSING_MS = 5 * 60 * 1000;

export function retryDelayMs(attempt: number): number {
  return Math.min(15_000 * 2 ** Math.max(0, attempt - 1), 15 * 60 * 1000);
}

export function deliveryStatusLabel(status?: string | null): DeliveryStatusLabel {
  switch (status) {
    case DELIVERY_STATUS.DONE:
      return 'DONE';
    case DELIVERY_STATUS.SCHEDULED:
      return 'SCHEDULED';
    case DELIVERY_STATUS.FAILED:
      return 'FAILED';
    case DELIVERY_STATUS.CANCELLED:
      return 'ANNULÉ';
    case DELIVERY_STATUS.UNSUBSCRIBED:
      return 'UNSUBSCRIBED';
    case DELIVERY_STATUS.DONE_UNSUBSCRIBED:
      return 'DONE_UNSUBSCRIBED';
    case DELIVERY_STATUS.PENDING:
    case DELIVERY_STATUS.SENDING:
      return 'EN_COURS';
    default:
      return 'EN_ATTENTE';
  }
}

export function deliveryDisplayDate(delivery: {
  status: string;
  sentAt?: Date | null;
  scheduledFor?: Date | null;
  updatedAt?: Date | null;
  createdAt?: Date | null;
}): Date | null {
  if (delivery.status === DELIVERY_STATUS.DONE && delivery.sentAt) return delivery.sentAt;
  if (delivery.status === DELIVERY_STATUS.SCHEDULED && delivery.scheduledFor) {
    return delivery.scheduledFor;
  }
  return delivery.updatedAt ?? delivery.createdAt ?? null;
}
