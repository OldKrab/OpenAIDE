package io.openaide.android

/**
 * A ready phone connects first (ADR-0070), preserving the pairing on failure or
 * cancellation. Without a local workspace, Forget ends the connection and leaves
 * the choice of the next workspace to the user.
 *
 * Called on the main thread; kept free of Android so the rules can be tested.
 */
internal object ComputerForget {
    /** The phone's pairings as forgetting needs them. */
    interface Pairings {
        /** The paired computer in use, or null while this phone is. */
        fun inUse(): String?
        fun phoneReady(): Boolean
        fun forget(id: String)
        fun showConnection()
    }

    fun interface Log { fun record(outcome: String, fields: Map<String, String>) }

    /** Forgets [id]; [redraw] shows the shorter list when the page stays, and [reply] answers once. */
    fun <C> forget(id: String, operationId: String?, pairings: Pairings, switch: ComputerSwitch<C>, log: Log, redraw: Runnable, reply: ComputerSwitch.Reply) {
        val inUse = pairings.inUse()
        val operation = ComputerSwitch.operationId(operationId)
        val fields = mapOf("operation_id" to operation)
        if (inUse != id || !pairings.phoneReady()) {
            if (switch.switching) {
                log.record("kept", fields + ("cause" to "switching"))
                reply.done(null, "Another computer is still connecting. Wait for it, or cancel it first.")
                return
            }
            if (runCatching { pairings.forget(id) }.isFailure) {
                log.record("failed", fields + ("error_class" to "store"))
                reply.done(null, "OpenAIDE could not forget that computer. Try again.")
                return
            }
            if (inUse == id) {
                log.record("setup", fields)
                reply.done("forgotten", null)
                pairings.showConnection()
            } else {
                log.record("other", fields)
                redraw.run()
                reply.done("forgotten", null)
            }
            return
        }
        switch.request(inUse, null, operation) { outcome, problem ->
            if (outcome != "switched") {
                // Cancelled, or not switched: the computer stays paired and in use.
                log.record("kept", fields + ("cause" to (outcome ?: "switch_failed")))
                reply.done(outcome, problem)
                return@request
            }
            val forgotten = runCatching { pairings.forget(id) }.isSuccess
            if (forgotten) log.record("current", fields) else log.record("failed", fields + ("error_class" to "store"))
            // The switch replaces the page after this answer.
            if (forgotten) reply.done("switched", null)
            else reply.done(null, "This phone is now in use, but OpenAIDE could not forget that computer. Try again.")
        }
    }
}
