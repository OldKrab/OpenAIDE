package io.openaide.android

import io.openaide.android.release.Platform
import io.openaide.android.release.ReleaseException
import io.openaide.android.release.betasByDefault as sharedBetasByDefault
import io.openaide.android.release.chooseUpdate
import io.openaide.android.release.installerName
import io.openaide.android.release.releaseNotesUrl
import io.openaide.android.release.releasesUrl as sharedReleasesUrl
import io.openaide.android.release.responseLimitBytes

/**
 * This app's view of the shared release rule (openaide-rs/app-release), which the
 * Windows Desktop App uses too: which GitHub release updates this app, and where its
 * APK and notes are. The rule fixes the release address and requires the APK to be
 * the release's own asset with the digest GitHub computed, so a release response
 * cannot redirect the download. AppUpdates owns the requests and the download.
 */
object AppRelease {
    /** A release that updates this app, with what GitHub reports about its APK. */
    class Offer(
        @JvmField val version: String,
        @JvmField val notes: String,
        @JvmField val url: String,
        @JvmField val sha256: String,
        @JvmField val sizeBytes: Long,
        @JvmField val publishedAt: String?,
    )

    /** A release that cannot be trusted or read; `reason` is a stable, metadata-only log value. */
    class Rejected(@JvmField val reason: String) : Exception(reason)

    @JvmField val MAX_RESPONSE_BYTES: Long = responseLimitBytes().toLong()

    /** The GitHub API address to ask: the latest stable release, or recent releases with betas. */
    @JvmStatic fun releasesUrl(betas: Boolean): String = sharedReleasesUrl(betas)

    /** Whether betas are on before the user chooses: a beta build keeps getting betas. */
    @JvmStatic fun betasByDefault(installed: String): Boolean = sharedBetasByDefault(installed)

    /** The APK file name of `version`; throws IllegalArgumentException for a version that is not a release. */
    @JvmStatic fun assetName(version: String): String = valid { installerName(version, Platform.ANDROID) }

    /** The release page of `version`; throws IllegalArgumentException for a version that is not a release. */
    @JvmStatic fun notesUrl(version: String): String = valid { releaseNotesUrl(version) }

    /** The offer when GitHub's `response` holds a release newer than `installed`, otherwise null. */
    @JvmStatic
    @Throws(Rejected::class)
    fun offer(response: String, installed: String, betas: Boolean): Offer? = shared {
        chooseUpdate(response, installed, Platform.ANDROID, betas)
    }?.let { Offer(it.version, it.notes, it.url, it.sha256, it.sizeBytes.toLong(), it.publishedAt) }

    private inline fun <T> shared(call: () -> T): T = try {
        call()
    } catch (error: ReleaseException) {
        throw Rejected(reason(error))
    }

    private inline fun <T> valid(call: () -> T): T = try {
        call()
    } catch (error: ReleaseException) {
        throw IllegalArgumentException("Invalid app release version")
    }

    private fun reason(error: ReleaseException): String = when (error) {
        is ReleaseException.MalformedRelease -> "malformed_release"
        is ReleaseException.AssetMissing -> "asset_missing"
        is ReleaseException.AssetUnverified -> "asset_unverified"
        is ReleaseException.AssetTooLarge -> "asset_too_large"
        is ReleaseException.InvalidVersion -> "invalid_version"
    }
}
