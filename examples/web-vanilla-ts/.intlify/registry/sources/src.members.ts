/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { intent, mf2 } from 'intlify'

/* @intlify { "description": "Who the member is, by their role in the workspace" } */
const memberRole = mf2`.input {$role :string}
.match $role
admin {{{$name} manages this workspace.}}
member {{{$name} is a member.}}
* {{{$name} is a guest.}}`

/**
 * Say who the member is by their role, and how many seats the workspace
 * uses. The role chooses the sentence; a role the message does not name is
 * a guest's.
 *
 * @param name - The member's name.
 * @param role - The member's role, such as `admin` or `member`.
 * @param used - How many seats are used.
 */
export function render(name: string, role: string, used: number): void {
  const member = document.querySelector('#member')!
  const seats = document.querySelector('#seats')!

  member.textContent = intent(memberRole, { name, role })
  seats.textContent = intent('Seats used: {$used}', { used })
}
