-- Baseline SQLite aligné sur prisma/schema.prisma.
-- Idempotent : peut être appliqué à une base existante créée par `prisma db push`.
-- Les colonnes legacy (`external_id`, `external_message_id`) sont conservées pour la
-- compatibilité de schéma ; elles ne sont plus écrites par le code Rust.

CREATE TABLE IF NOT EXISTS "users" (
    "id_telegram" BIGINT NOT NULL PRIMARY KEY,
    "username" TEXT,
    "display_name" TEXT,
    "current_reminder_ref" TEXT,
    "current_poll_ref" TEXT,
    "last_immediate_send_at" DATETIME,
    "created_at" DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    "updated_at" DATETIME NOT NULL
);

CREATE TABLE IF NOT EXISTS "workflows" (
    "id" TEXT NOT NULL PRIMARY KEY,
    "nom" TEXT NOT NULL,
    "is_active" BOOLEAN NOT NULL DEFAULT true
);

CREATE TABLE IF NOT EXISTS "triggers" (
    "id" TEXT NOT NULL PRIMARY KEY,
    "workflow_id" TEXT NOT NULL,
    "trigger_type" TEXT NOT NULL,
    "ext_ref" TEXT NOT NULL,
    "is_active" BOOLEAN NOT NULL DEFAULT true,
    "status" TEXT NOT NULL DEFAULT 'EN_ATTENTE',
    CONSTRAINT "triggers_workflow_id_fkey" FOREIGN KEY ("workflow_id") REFERENCES "workflows" ("id") ON DELETE CASCADE ON UPDATE CASCADE
);

CREATE TABLE IF NOT EXISTS "workflow_steps" (
    "id" TEXT NOT NULL PRIMARY KEY,
    "workflow_id" TEXT NOT NULL,
    "step_order" INTEGER NOT NULL,
    "action_type" TEXT NOT NULL,
    "config_payload" JSONB NOT NULL,
    CONSTRAINT "workflow_steps_workflow_id_fkey" FOREIGN KEY ("workflow_id") REFERENCES "workflows" ("id") ON DELETE CASCADE ON UPDATE CASCADE
);

CREATE TABLE IF NOT EXISTS "subscriptions" (
    "id" TEXT NOT NULL PRIMARY KEY,
    "user_id" BIGINT NOT NULL,
    "workflow_id" TEXT NOT NULL,
    "status" TEXT NOT NULL DEFAULT 'ACTIVE',
    "created_at" DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT "subscriptions_user_id_fkey" FOREIGN KEY ("user_id") REFERENCES "users" ("id_telegram") ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT "subscriptions_workflow_id_fkey" FOREIGN KEY ("workflow_id") REFERENCES "workflows" ("id") ON DELETE CASCADE ON UPDATE CASCADE
);

CREATE TABLE IF NOT EXISTS "campaign_runs" (
    "id" TEXT NOT NULL PRIMARY KEY,
    "workflow_id" TEXT NOT NULL,
    "trigger_id" TEXT NOT NULL,
    "status" TEXT NOT NULL DEFAULT 'RUNNING',
    "started_at" DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    "finished_at" DATETIME,
    "target_count" INTEGER NOT NULL DEFAULT 0,
    "sent_count" INTEGER NOT NULL DEFAULT 0,
    "failed_count" INTEGER NOT NULL DEFAULT 0,
    "cancelled_count" INTEGER NOT NULL DEFAULT 0,
    "operator_id" BIGINT,
    "message_text" TEXT,
    "created_at" DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    "updated_at" DATETIME NOT NULL,
    CONSTRAINT "campaign_runs_workflow_id_fkey" FOREIGN KEY ("workflow_id") REFERENCES "workflows" ("id") ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT "campaign_runs_trigger_id_fkey" FOREIGN KEY ("trigger_id") REFERENCES "triggers" ("id") ON DELETE CASCADE ON UPDATE CASCADE
);

CREATE TABLE IF NOT EXISTS "deliveries" (
    "id" TEXT NOT NULL PRIMARY KEY,
    "user_id" BIGINT NOT NULL,
    "trigger_id" TEXT NOT NULL,
    "subscription_id" TEXT NOT NULL,
    "step_id" TEXT NOT NULL,
    "mode" TEXT NOT NULL,
    "status" TEXT NOT NULL DEFAULT 'PENDING',
    "chat_id" TEXT,
    "run_id" TEXT,
    "external_message_id" TEXT,
    "scheduled_for" DATETIME,
    "sent_at" DATETIME,
    "attempts" INTEGER NOT NULL DEFAULT 0,
    "last_error" TEXT,
    "created_at" DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    "updated_at" DATETIME NOT NULL,
    CONSTRAINT "deliveries_user_id_fkey" FOREIGN KEY ("user_id") REFERENCES "users" ("id_telegram") ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT "deliveries_trigger_id_fkey" FOREIGN KEY ("trigger_id") REFERENCES "triggers" ("id") ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT "deliveries_subscription_id_fkey" FOREIGN KEY ("subscription_id") REFERENCES "subscriptions" ("id") ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT "deliveries_step_id_fkey" FOREIGN KEY ("step_id") REFERENCES "workflow_steps" ("id") ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT "deliveries_run_id_fkey" FOREIGN KEY ("run_id") REFERENCES "campaign_runs" ("id") ON DELETE SET NULL ON UPDATE CASCADE
);

CREATE TABLE IF NOT EXISTS "execution_tasks" (
    "id" TEXT NOT NULL PRIMARY KEY,
    "subscription_id" TEXT NOT NULL,
    "step_id" TEXT NOT NULL,
    "run_at" DATETIME NOT NULL,
    "status" TEXT NOT NULL DEFAULT 'PENDING',
    "attempts" INTEGER NOT NULL DEFAULT 0,
    "external_id" TEXT,
    "delivery_id" TEXT,
    "created_at" DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    "updated_at" DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT "execution_tasks_subscription_id_fkey" FOREIGN KEY ("subscription_id") REFERENCES "subscriptions" ("id") ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT "execution_tasks_step_id_fkey" FOREIGN KEY ("step_id") REFERENCES "workflow_steps" ("id") ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT "execution_tasks_delivery_id_fkey" FOREIGN KEY ("delivery_id") REFERENCES "deliveries" ("id") ON DELETE SET NULL ON UPDATE CASCADE
);

CREATE UNIQUE INDEX IF NOT EXISTS "subscriptions_user_id_workflow_id_key" ON "subscriptions"("user_id", "workflow_id");
CREATE UNIQUE INDEX IF NOT EXISTS "triggers_trigger_type_ext_ref_key" ON "triggers"("trigger_type", "ext_ref");
CREATE INDEX IF NOT EXISTS "triggers_ext_ref_idx" ON "triggers"("ext_ref");
CREATE UNIQUE INDEX IF NOT EXISTS "workflow_steps_workflow_id_step_order_key" ON "workflow_steps"("workflow_id", "step_order");
CREATE INDEX IF NOT EXISTS "deliveries_trigger_id_user_id_created_at_idx" ON "deliveries"("trigger_id", "user_id", "created_at");
CREATE INDEX IF NOT EXISTS "deliveries_status_scheduled_for_idx" ON "deliveries"("status", "scheduled_for");
CREATE INDEX IF NOT EXISTS "deliveries_run_id_idx" ON "deliveries"("run_id");
CREATE INDEX IF NOT EXISTS "campaign_runs_workflow_id_started_at_idx" ON "campaign_runs"("workflow_id", "started_at");
CREATE INDEX IF NOT EXISTS "campaign_runs_trigger_id_started_at_idx" ON "campaign_runs"("trigger_id", "started_at");
CREATE INDEX IF NOT EXISTS "execution_tasks_status_run_at_idx" ON "execution_tasks"("status", "run_at");
CREATE INDEX IF NOT EXISTS "execution_tasks_delivery_id_idx" ON "execution_tasks"("delivery_id");
