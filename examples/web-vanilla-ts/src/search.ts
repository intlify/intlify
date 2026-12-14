/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

/**
 * Give the search field its hint and title, name the button that clears it
 * for screen readers, and describe the logo. Each text is an attribute, and
 * each is translated as the page's other text is.
 */
export function render(): void {
  const field = document.querySelector<HTMLInputElement>('#search')!
  const clear = document.querySelector('#clear')!
  const logo = document.querySelector<HTMLImageElement>('#logo')!

  field.setAttribute('placeholder', 'Search messages')
  field.title = 'Search by sender or subject'
  clear.setAttribute('aria-label', 'Clear the search')
  logo.alt = 'Intlify logo'
}
