# Changelog

What changed in each release of GalleryCtrl for Linux, newest first. Every release on the [Releases page](https://github.com/VoidedKN0X/GalleryCtrl-Linux/releases) has the same notes, with the download and its SHA-256.

This file follows the release list in the app's AppStream metadata (`data/com.vknxworks.GalleryCtrl.metainfo.xml`), which is what GNOME Software shows.

## v1.0.27 (2027-01-02)

**Fixed**

- With the phone on its side and the keyboard open there is only a low strip left for the app. The field you type in now stays in sight there in more cases, also with very large text
- A newer library for the connection with the phone's keyring, where the app keeps its keys

Tested on a PC with the phone's system and made-up pictures: pictures moved into the vault and out again, a backup of the vault with a wrong and the right password; 400 starts with and without a PIN. On a Fairphone 6: the update from 1.0.26 with a PIN, a wrong and the right PIN, five starts while locked. Not tried: a large library.

## v1.0.26 (2027-01-01)

**Fixed:** **Enter goes on in the vault's password windows.** When you save a copy of the vault or bring one back, Enter did nothing after the password. Now it does what the button does, once the password is right to go on with.

- The photo details write 4,2 mm with a comma in Dutch, French and German.
- Long German words break where a syllable ends.
- A file read at the very moment it is saved for the first time no longer counts as damaged.


Tested on a PC in the phone's system (PIN after a damaged and a missing lock file, locked starts from cold, all pages in German with larger text, a vault copy saved, a wrong and the right password, and brought back). On a Fairphone 6: the update from 1.0.25 with a PIN, a wrong and the right one, locked again when covered. Not tried: two starts at exactly the same moment outside the automatic tests.

## v1.0.25 (2026-12-31)

**Fixed:** **Small videos of a simple kind, as many chat apps make them, no longer stand still after a jump.** On the Fairphone 6, in 1.0.24, the picture of such a video stopped for good when you jumped in it or when it started over, because the phone's video decoder can't take a jump there. The processor plays them now. If the picture of another video on this phone stays away for 10 seconds after a jump, the app says so, and "Try again" goes on at the place you jumped to; a paused video stays paused. All of this was only seen on a Fairphone 6 with made-up films: small ones of this kind with a jump, the end and starting over; the fault brought about on purpose, with the message and "Try again", playing and paused; a usual video, which still plays with the phone's decoder; the update from 1.0.24 with a PIN, a wrong and the right PIN. On a PC with the phone's system: a picture that never comes, one that comes after 5 seconds, a video closed in between, and 400 starts with and without a PIN. Not tried: a video from a real chat app.

## v1.0.24 (2026-12-31)

**Fixed:** **Videos of some sizes no longer stop the app.** On the Fairphone 6, jumping in a video of for example 640x352, 640x480 or 1920x800 could make the app hang and close, because the phone's video decoder can't take a jump at such sizes. These videos now play without that decoder, and their small pictures come again. When a video stops all the same, the app says so, and "Try again" goes on at the same place. After a window to save a file, the app could now and then close by itself; that is fixed. Tested on a Fairphone 6 with made-up videos (640x352, 640x480, 1920x800 and 4K HEVC): the small pictures, playing, a jump, the end and starting over; the update from 1.0.23 with a PIN, a wrong and the right PIN. On a PC with the phone's system: the message and "Try again", a video in the vault, and 400 starts with and without a PIN. Not tried: a video from every camera.

## v1.0.23 (2026-12-30)

**Fixed: "Forgot PIN?" asks the keyring first.** When the keyring's password question was closed or not answered, everything in the vault was already deleted although the app lock stayed on. Now nothing is erased until the keyring is open.

**Better: large text.** The date and folder above an open photo are no longer cut when the text is large.

Tested on a Fairphone 6: updating over 1.0.22 with an app PIN, a wrong and a right PIN, and five starts from the lock page. "Forgot PIN?" with the keyring's question closed, unanswered and answered late was tested on a PC with the phone's system. Not tried: turning the phone itself and a real finger on the screen.

## v1.0.22 (2026-12-30)

**Fixed: more time for the keyring's password.** When you open the vault while the keyring is locked, you have two minutes to type its password. The question used to go away after 15 seconds.

**Fixed: a video that hangs twice**, or that gets a new place while it is being opened again, goes on playing from the place you chose last.

**Better:** the hints in search fields and other text fields fit on a narrow screen and at a large text size. The example for searching by date now stands under the search field.

Tested on a Fairphone 6 (postmarketOS with Phosh): updating over 1.0.21 with an app PIN set, a wrong and the right PIN, five starts from the lock page, and large text. On a PC with the same system: every page upright and on its side at normal and large text size, a vault opened with a password typed after 25 seconds, many new places in a playing video, 200 starts, 100 of them locked, and the keyring services gnome-keyring and oo7. The video that hangs was played in the app's own tests only. Not tried: turning the phone itself, and a real finger on the screen.

## v1.0.21 (2026-12-30)

**Fixed:** a PIN typed while the phone asks for the keyring's password now says "Waiting for the keyring", and GalleryCtrl opens by itself after the answer.

**Fixed:** with large text the buttons above an open photo stay round.

Checked on a PC with the phone's system and made-up data: the keyring's password asked and answered late, also with a PIN typed in the meantime; the pages in German with large text and long names; 400 starts one after another, half of them with the app lock on and half on one processor core. On a Fairphone 6: updated from the last version with an app PIN, a wrong and the right PIN, five starts. Not tried: a real finger on the screen.

## v1.0.20 (2026-12-30)

**Better:** On the app lock's page a wrong PIN is now always told in sight, also with the phone on its side and the page scrolled down. During the wait after five wrong tries the page stays where you scrolled it, so "Forgot PIN?" can be reached. When "Forgot PIN?" isn't confirmed, the page says that nothing was deleted, and the PIN pad works again at once.

JPEG XL pictures are no longer opened, whatever the file is called: a damaged one could keep the system's picture reader busy for ever. The viewer says "JPEG XL pictures can't be shown". One that is already in your vault stays there, and "Restore to library" gives it back unchanged.

At large text the storage page puts the size under the name, and long names, dates and titles go on in a second or third line instead of being cut. The Albums tab has a folder as its symbol; before, both tabs looked the same. In German your device is called "Smartphone" everywhere.

Tested on a Fairphone 6: updating over 1.0.19 with an app PIN, unlocking by touch and with typed digits, looking at photos. The rest was seen in the same system on a PC, among it a vault filled by 1.0.19 with PNG, JPEG, HEIC, AVIF and JPEG XL pictures. Turning the phone itself and a finger on the screen were not tried.

## v1.0.19 (2026-12-29)

**Changed:** "Forgot PIN?" on the lock screen asks for your phone's password before it deletes the vault. A wrong password, or closing the question, deletes nothing.

**Fixed:** with a keyboard, Enter on the PIN page always gives the PIN. Before, it could press a number button instead.

**Fixed:** with large text, page titles and headings go over two lines instead of being cut off. In Storage, the names of the largest files line up.

Checked on a PC with the phone's system: "Forgot PIN?" with a wrong and a closed question, with a fingerprint during the question, and with two taps at once (nothing was deleted each time), and confirmed (the vault and its key were gone, your photos were not touched). On a Fairphone 6: updated over 1.0.18 with an app PIN and three photos in the vault, and "Forgot PIN?" refused and confirmed with a stand-in for the phone's question. Not tried: the phone's own password question with a real password, and a real finger on the screen.

## v1.0.18 (2026-12-29)

with two fingers a photo you had already moved with one finger can be zoomed. Before, the second finger did nothing when it came later, and the photo could stay hanging to the side until you touched the screen again.

**Fixed:** swiping from the left edge of the screen always takes you back to your photos. Before, it went to the previous photo.

**Fixed:** "Info" scrolls when your finger starts on one of the values. With a mouse you can still mark them.

Checked on a PC with the phone's system and a stand-in for a finger: zooming, moving and closing photos, the next and previous photo, and "Info" with large text. On a Fairphone 6: updated over 1.0.17 with an app PIN, zooming and moving a photo with a stand-in for a mouse, "Info", and large text. Not tried: a real finger on the screen, and turning the phone itself.

## v1.0.17 (2026-12-29)

**Better:** when you turn the phone while typing, or the keyboard opens, the field you type in stays in sight and you go on typing in it, also in questions such as "Rename". Enter confirms there.

**Better:** "Search" keeps the cursor in its field also when the phone is busy.

**Better:** with the phone on its side the pages scroll to their last line above the tabs, also "No photos yet". Without any folder, Albums no longer shows an empty heading.

Checked on a Fairphone 6 with made-up photos and a test build of the same code: update from 1.0.16 with a PIN, a wrong PIN refused, selecting with a long press, searching, large text. The rest was checked on a PC with the phone's system, also holding, tapping, scrolling and going to the next photo with a stand-in for a finger. Not tried: turning the phone itself and a real finger with this version.

## v1.0.16 (2026-12-28)

**Better:** at a large text size, long answers and lines are shown whole. With the phone on its side, long messages scroll and a sheet stays within the screen.

**Fixed:** the app PIN and the key of the vault survive a change of the phone's keyring service (from gnome-keyring to oo7). Before, a PIN changed after such a switch could end up in the keyring twice. Also closed: in rare cases a check at the start could keep the app from opening (seen in another Ctrl app, not in this one).

Checked on a Fairphone 6 with made-up pictures: large text, update from 1.0.15 with a PIN and pictures in the vault, PIN changed, old PIN refused, the vault's pictures still open. The pages on their side and the change of keyring service were checked on a PC with the phone's system.

## v1.0.15 (2026-12-27)

Saving your settings over an older file replaces it only when the new one is complete. If you unlock with your finger, the app asks for your PIN once after this update; after that only the fingers enrolled at that moment open it, and a finger added later asks for the PIN first. If the app locks while you change your PIN or turn the lock off, that ends and nothing is changed behind it; when you leave Settings during the question for your finger, the reader is given back. At large text the headings of the days, the storage page, the duplicates page, the PIN page and the buttons fit the screen. A small file that says it has thousands of millions of pixels took all of the phone's memory and closed the app; photos above 110 megapixels are now left closed, with a sentence instead of the picture. A photo or video that is damaged says so too, instead of staying black, and so does a file no app on the phone opens. A download that gets its real name when it is finished shows up at once. The password for a vault export can be typed right away. Taps and double taps work on a photo you zoomed in on. Renaming says the right reason when a folder can't be changed, and at large text the bar for selected photos fits the screen. Tried on a PC with the phone's system, with made-up photos and a stand-in for the fingerprint reader, in English, Dutch, German and French; on a Fairphone 6: the update from 1.0.14 with its PIN and stand-in finger, a restart, the vault with PIN and finger, scrolling through 420 photos, a download that is renamed, damaged photos and a damaged video, zooming, the duplicates page, saving settings over an older file, and saving with no room left; a real finger was not tried.

## v1.0.14 (2026-12-26)

**Fixed:** GalleryCtrl now says so when a favourite or a setting can't be saved, for example because the phone's storage is full. Turning on fingerprint unlock asks for your PIN first. Tried on the phone with test pictures: a favourite that couldn't be saved and the same one saved afterwards, and the update from 1.0.13 with a PIN. The fingerprint part was tried with a stand-in reader, not with a real finger.

## v1.0.13 (2026-12-25)

Moving along a video could freeze the whole app: seen on a phone with 1.0.12 in two starts out of two, once with a tap on the bar and once while dragging it. With the repair the same video played on in all eleven starts, with taps, drags, a pause and closing it in the middle of a jump. Pause now also works while the video is still on its way to a new place, and a video in that moment is paused too once another app has been in front for a few seconds. If the phone's video decoder still gets stuck, the video is opened again at the wanted place; whether that helps then isn't known.

Playing, pausing and closing a video no longer wait for the phone's sound service, so the window stays usable when that doesn't answer. (Not tried: a sound service that falls silent in the middle of a jump.) The keys of the PIN page stay in place while its text changes; at large text, taps could miss. Settings that can't be deleted after "Forgot PIN?" are told (going by the code).

New: short vibrations on tabs, switches and PIN keys, and a firmer one for a wrong PIN and for holding a photo, in the same places as on Android. They follow the phone's own feedback setting. Fingerprint not tried.

## v1.0.12 (2026-12-25)

Photos in the vault that were still on the phone but no longer shown come back. When 1.0.11 couldn't open the vault's list, it set that list aside and started a new one: the photos of the old list stayed in the vault, but you didn't see them. They are in the list again; a photo gets a made-up name when the old list can't be opened. The old list itself stays where it is. A settings file, favourites or lock record that is there but can't be opened is kept under another name and you are told once; it no longer counts as empty. When a delete from the vault fails, the photo stays and GalleryCtrl says so. When not everything could be deleted after "Forgot PIN?", the app lock stays on and says so. When the vault's key isn't in the keyring, the vault page says that nothing was deleted and what you can do. Seen on a Fairphone 6 with made-up photos: the photos coming back, deleting and restoring one of them, "Forgot PIN?" with a keyring that doesn't answer, and the page about the missing key (the key was taken out of a test keyring). A delete that is cut off or fails was only tried in automatic tests.

## v1.0.11 (2026-12-23)

The app lock's settings now say correctly that your phone checks the fingerprint.

## v1.0.10 (2026-12-23)

Forgot the PIN: the encrypted vault is now erased before the lock comes off, and a reset that was interrupted is finished at the next start before anything shows. It says what goes and asks twice; your photo folders are not touched. Longer captions on the Storage page wrap.

## v1.0.9 (2026-12-22)

**New:** A password-protected copy of the vault: Vault > menu > Export the vault to a file writes everything in it to one encrypted file you can keep elsewhere, and Bring in a vault export adds such a file back, on this or another phone (until now a lost or reset phone took the vault with it). Tapping the tab that is already open scrolls back to the top, and long messages wrap instead of being cut off.

## v1.0.8 (2026-12-21)

RAW photos (DNG) showed as black pictures: GalleryCtrl now develops them itself, also the ones taken before. Thumbnails were stored at the full size of the photo (slow, and hundreds of MB): they are small again and sharp in the grid.

## v1.0.7 (2026-12-18)

The app lock is harder to get around: the PIN is also tied to a secret in the phone's keyring, the lock stays on when its settings file is removed, the app locks when the phone's screen locks. PINs of 10 to 12 digits fit on the lock screen. Messages appear above the tab bar. No readable thumbnails of vault items stay behind.

## v1.0.6 (2026-12-16)

Privacy and polish: data the app keeps (history, recents, saved forecasts and similar) is now encrypted at rest with a key in your keyring; GalleryCtrl no longer leaves thumbnails of vaulted or deleted photos behind; lower idle CPU in SkyCtrl; layout fixes found in the final review.

## v1.0.5 (2026-12-15)

The floating tab bar sits lower: 12 px above the bottom edge instead of higher up, with lists, mini player, buttons and toasts moved along.

## v1.0.4 (2026-12-15)

Fixes from a security review and testing on a real phone: the app lock checks one PIN at a time (also for Enter on a keyboard), plus app-specific fixes listed in the commits.

## v1.0.3 (2026-12-15)

Full review: memory leaks fixed, lower idle battery use, smoother scrolling with the Android blur, text grows with the system text size, no keyboard popping up on page open, a "Run in the background" switch where the app can run in the background, translations and dates in your language, and many smaller look and stability fixes.

## v1.0.2 (2026-12-14)

Screens line up with the Android app: content and top bars 20 px from both edges, no doubled top bar padding.

## v1.0.1 (2026-12-14)

The Ctrl Tonal look of the Android app: colours from one tone (colour from the system accent by default), floating tab bar, new cards and top bars, Enhance! pill, system fonts. Storage tiles no longer run wider than the screen.

## v1.0.0 (2026-12-14)

First release.
