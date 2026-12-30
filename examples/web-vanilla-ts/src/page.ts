/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { intent } from 'intlify'

import { render as renderActivity } from './activity'
import { render as renderApp } from './app'
import { render as renderBilling } from './billing'
import { render as renderFooter } from './footer'
import { render as renderHelp } from './help'
import { render as renderInbox } from './inbox'
import { render as renderMembers } from './members'
import { greeting } from './messages'
import { render as renderSearch } from './search'
import { render as renderShortcuts } from './shortcuts'
import { render as renderStatus } from './status'

import type { Amount, DateTime } from 'intlify'

/** Who is signed in. */
/* @intlify { "noIntent": "A user name" } */
const USER = 'Ada'

/** What the page's controls and data give it to show. */
export interface View {
  /** How many messages the inbox holds. */
  readonly messages: number
  /** Whether changes are being saved. */
  readonly pending: boolean
  /** What the server says while it saves, shown as it is. */
  readonly detail: string
  /** The member's role. */
  readonly role: string
  /** How many seats the workspace uses. */
  readonly seats: number
  /** The plan's price, with its currency. */
  readonly price: Amount
  /** How many people view the invoice. */
  readonly viewers: number
  /** When the document was last updated. */
  readonly updated: Date
  /** The day the document is due. */
  readonly due: DateTime
}

/**
 * The example page, which shows each of its parts in the locale of the
 * Localizer that instantiated this module.
 */
export default class Page {
  /**
   * Show every part of the page.
   *
   * @param view - What the page shows.
   */
  show(view: View): void {
    renderApp(USER)
    // The page greets the user a second time, with the declaration the
    // header's greeting shares.
    const second = document.querySelector('#second')!
    second.textContent = intent(greeting, { name: USER })
    renderInbox(view.messages, 12.3)
    renderStatus(view.pending, view.detail)
    renderSearch()
    renderMembers(USER, view.role, view.seats)
    renderBilling(view.price, 0.15, view.viewers)
    renderActivity(view.updated, view.due)
    renderHelp()
    renderShortcuts()
    renderFooter(view.updated.getUTCFullYear())
  }
}
