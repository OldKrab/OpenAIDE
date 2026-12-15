import { randomUUID } from "node:crypto";

/** All views in one extension host share its workbench notification surface. */
export const notificationClientId = randomUUID();
