// C interface to the Quick Share engine. Implemented in crates/qsp-ios/src/lib.rs.
// Strings are UTF-8. Every returned `char *` must be released with qsp_string_free.
#ifndef QSP_IOS_H
#define QSP_IOS_H

#include <stdbool.h>
#include <stdint.h>

typedef struct QspEngine QspEngine;

/// Receives one engine event as JSON, on a background thread. `json` is only valid during the call.
typedef void (*QspEventCallback)(const char *_Nonnull json, void *_Nullable context);

/// Starts listening for transfers. Returns NULL and sets `error` when that fails.
QspEngine *_Nullable qsp_start(const char *_Nonnull device_name,
                               const char *_Nonnull download_dir,
                               bool is_tablet,
                               QspEventCallback _Nonnull callback,
                               void *_Nullable context,
                               char *_Nullable *_Nonnull error);
/// Stops everything and frees the engine. No callback runs after this returns.
void qsp_stop(QspEngine *_Nonnull engine);
void qsp_string_free(char *_Nullable string);

/// Applies the user's settings. `options` is JSON: {"deviceName", "visibility": "everyone" |
/// "trusted_only" | "paused", "trustedFingerprints": [], "autoAcceptTrusted", "autoAcceptQr",
/// "sortByType", "trustedDeviceFolders"}. Returns NULL on success, or a message to show.
char *_Nullable qsp_configure(const QspEngine *_Nonnull engine, const char *_Nonnull options);

/// {"instanceName","txtN","port"} to publish over Bonjour, or NULL while hidden.
char *_Nullable qsp_advertisement(const QspEngine *_Nonnull engine);
/// `addresses` is a JSON array such as ["192.168.1.5:4242"].
void qsp_device_found(const QspEngine *_Nonnull engine, const char *_Nonnull instance_name,
                      const char *_Nullable txt_n, const char *_Nonnull addresses);
void qsp_device_lost(const QspEngine *_Nonnull engine, const char *_Nonnull instance_name);

// These return NULL on success, or a message to show.
/// `paths` is a JSON array. Reads the file list first, so call it off the main thread.
char *_Nullable qsp_send_files(const QspEngine *_Nonnull engine, const char *_Nonnull transfer_id,
                               const char *_Nonnull device_id, const char *_Nonnull paths);
char *_Nullable qsp_send_text(const QspEngine *_Nonnull engine, const char *_Nonnull transfer_id,
                              const char *_Nonnull device_id, const char *_Nonnull content, bool is_link);
char *_Nullable qsp_use_scanned_qr(const QspEngine *_Nonnull engine, const char *_Nonnull url);

void qsp_respond(const QspEngine *_Nonnull engine, const char *_Nonnull transfer_id, bool accept);
void qsp_cancel_send(const QspEngine *_Nonnull engine, const char *_Nonnull transfer_id);

/// Creates a code for the other phone to scan and returns its URL.
char *_Nonnull qsp_create_send_qr(const QspEngine *_Nonnull engine);
void qsp_clear_send_qr(const QspEngine *_Nonnull engine);
void qsp_clear_scanned_qr(const QspEngine *_Nonnull engine);

#endif
